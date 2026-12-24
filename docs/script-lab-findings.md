# LP4-01 脚本引擎技术验证结论

| 项目 | 内容 |
|---|---|
| 验证工程 | `crates/script-lab`（工作区成员，8 个测试全部通过） |
| 验证日期 | 2026-12-24 |
| 引擎 | rquickjs 0.15.0（feature `futures`），绑定 Bellard QuickJS（非 quickjs-ng） |
| 运行环境 | Windows 11，Rust 1.100，tokio `current_thread` 运行时 |
| 结论 | **技术方案可行，进入 P4 后续任务**；两处设计调整，见下 |

## 逐项结论

### 1. 空闲判定（原最大风险）——✅ 原生支持，风险解除

`AsyncRuntime::idle()` 存在且语义正确："Run all futures and jobs in the runtime until all are finished"，返回首个失败 job 的异常（`JobError`）。`pm.sendRequest` 的 pending Promise 会被 `idle()` 完整驱动到结束，测试 v2/v3/v7 验证了这一点。`is_job_pending()` / `drive()` 也可用。**无需自建空闲机制**（技术文档第 12 章的备选方案作废）。

注意：idle 的错误类型是 `JobError`（一个持有失败异常的 Send token），与 `rquickjs::Error` 之间没有 `From` 转换，应用壳映射时要手动转（生产实现里转成 `SCRIPT_ERROR`）。

### 2. `pm.sendRequest` 两种写法——✅ 都可行，但设计调整

**Promise 风格**：`rquickjs::function::Async` 包装 Rust 异步闭包，暴露为 JS 函数返回 Promise ✓。

**回调风格**：直接持有 `Function<'js>` 跨 await 会遇到两个问题——闭包需要命名生命周期参数（HRTB 推导失败），且引用会违反 `'static` 约束。

**采用的设计**：Rust 只暴露 `__send(url) -> Promise<JSON字符串>`，闭包只捕获 `'static` 的 Arc；Postman 的 `(err, res)` 回调语义由 ~20 行 JS shim 实现（`JSON.parse` + 回调分发 + 取消转 err）。测试 v3 验证回调语义与 Postman 一致。生产实现（LP4-04）沿用此设计。

### 3. 执行时限（无限循环）——✅ 中断处理器生效

`set_interrupt_handler(Some(Box::new(FnMut() -> bool)))`：闭包返回 true 时抛出不可捕获异常，`eval` 返回错误。300ms 时限的测试在时限附近终止 ✓。生产实现（LP4-02）用它实现 `scriptTimeoutMs`。取消令牌可以直接在 handler 闭包里检查（`cancel.is_cancelled()`），无需额外机制。

### 4. 内存上限——✅ 生效，但依赖 feature 组合

`set_memory_limit(2MiB)` 后脚本超限分配报错而非崩溃（测试 v5）✓。**关键前提**：rquickjs 默认 feature 只有 `std`（无自定义分配器），此时内存限制生效；如果启用了 `rust-alloc` 或 `allocator` feature，`set_memory_limit` 是 **no-op**（文档明确说明）。我们的依赖声明 `features = ["futures"]` 不带分配器 feature，限制生效。

### 5. Rust 异步函数暴露为 Promise——✅ `Async` 包装器

`Function::new(ctx, Async(async闭包))` 是官方模式。三个坑（都已在本工程解决）：

1. `Function::new` 要求闭包实现 `Fn`：捕获的所有状态用 `Arc` 共享，每次调用克隆。
2. 闭包不能引用 `ctx.with` / `async_with` 作用域里的 `Ctx`——见第 7 条的设计调整。
3. `async_with!` 宏已废弃，改用 `AsyncContext::async_with(async |ctx| {...})` 方法（返回 `WithFuture`，需 await）。

### 6. 内置库——✅ crypto-js 打包后在沙箱内运行正确

`scripts/vendor-js`（package.json + build.mjs）用 esbuild 把 crypto-js 打包成 IIFE（设置全局名 `CryptoJS`，72 KiB），编译期 `include_str!` 嵌入，脚本内 eval 后 `CryptoJS.HmacSHA256(...)` 结果为 64 位十六进制 ✓（测试 v6/v6b）。

**uuid 类库的依赖机制已验证**：QuickJS 没有 WebCrypto，Rust 侧在 eval 内置库前注入 `globalThis.crypto.getRandomValues`（测试 v6 调用计数正确）。LP4-05 打包 uuid 时沿此机制（uuid v4 依赖 `crypto.getRandomValues`）。

### 7. 生命周期陷阱（验证中发现，最重要的一条）——⚠ 设计约束

**`AsyncContext` 的克隆不能逃逸出 `ctx.with` / `async_with` 的作用域**。在作用域内 clone 出的 context 把克隆塞进 'static 闭包（如 `Async` 包装的函数），运行时会在 GC 断言 `list_empty(&rt->gc_obj_list)` 处直接 abort（不是 Rust panic，是 C 层 fail-fast，进程无法恢复）。

**规避方式**：需要 ctx 的异步工作分成两类——

- 挂载阶段（async_with 作用域内）只注册函数；
- 函数执行期间需要 ctx 的操作（如构建 JS 响应对象），**不在 Rust 侧做**：`__send` 返回 JSON 字符串，JS shim 里 `JSON.parse` 构建对象。

测试 v2 的初版正是踩中此坑（ctx 克隆进 'static 闭包 → abort），改为 JSON 字符串返回后通过。

### 8. 取消联动——✅

CancellationToken 与 HTTP 请求 `tokio::select!`；取消后以 `{cancelled: true}` 结束，shim 转成 Postman 的 err 回调，`idle()` 立即返回（测试 v7：3 秒延迟的请求在取消后毫秒级返回）。

### 9. 运行时线程模型——⚠ 必须单线程

未启用 `parallel` feature 时 rquickjs 的运行时/上下文 `!Send`。tokio 默认的多线程运行时把 future 跨 worker 线程轮询会直接 fail-fast（测试初版崩溃）。**生产实现约束：脚本沙箱必须跑在单线程执行环境**（`tokio::task::spawn_local` + LocalSet，或专用 current_thread 运行时的独立线程）。这是 LP4-02 实现时的硬约束，管线集成（LP4-06）时用 channel 与多线程的发送管线通信。

若未来需要跨线程，rquickjs 有 `parallel` feature（启用后 Context Send/Sync），性能代价与成熟度待评估——v1 不启用。

## 对技术文档的修订建议

| 位置 | 修订 |
|---|---|
| 6.6 脚本引擎 | 补充：`__send` 返回 JSON 字符串、回调语义由 JS shim 实现；脚本沙箱必须单线程（LocalSet/current_thread）；idle 的错误类型是 `JobError` |
| 6.5 管线 | 阶段 2 的脚本执行在单线程环境运行，与管线其余部分经 channel 通信 |
| 12 风险 | 删除"空闲判定不明确"一项（已验证可行）；新增"rquickjs 默认特性下不能启用 rust-alloc，否则内存上限失效" |

## 依赖与产物

- `rquickjs = { version = "0.15", features = ["futures"] }`（默认仅 std——保持如此，内存上限才生效）
- `scripts/vendor-js`：`pnpm install && pnpm build` 产出 `crates/script-lab/vendor/cryptojs.iife.js`（72 KiB，已提交）
- LP4-05 生产化时 vendor-js 增加 lodash / moment / uuid 与构建脚本扩展
