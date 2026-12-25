# LP6-02 安全审查记录

日期：2026-12-25 · 依据：技术文档 9.3 安全清单、第 6.6/6.8 章 · 结论：**清单全部通过**（1 项有已知限制，见 #7）。

## 9.3 清单逐项检查

| # | 检查项 | 结论 | 依据 |
|---|--------|------|------|
| 1 | 脚本只在点击发送时执行，运行在 6.6 沙箱 | ✅ 通过 | 引擎唯一入口是 `start_run` → 管线阶段 2；编辑器不会触发执行 |
| 2 | 导入只做静态分析，不执行任何脚本 | ✅ 通过 | `import_preview` 全链路（parse → plan → emit）无 `engine::run` 调用；oxc 只解析成 AST。回归：`drill_every_problem_has_a_conclusion` |
| 3 | 日志脱敏（Authorization/Proxy-Authorization/Cookie/Set-Cookie/代理密码） | ✅ 通过 | `redact.rs`：`redact_header` / `redact_proxy_url`，单测覆盖 |
| 4 | 响应内容不作 HTML 渲染 | ✅ 通过 | React 默认转义；描述的 Markdown 预览用 react-markdown（默认不渲染原始 HTML，LP3-07） |
| 5 | 应用自身不发起用户请求以外的网络连接（无遥测/无更新检查） | ✅ 通过 | `src-tauri/src` 无任何外联 URL；reqwest 只在发送管线与 `pm.sendRequest` 里使用 |
| 6 | 证书默认校验；关闭校验只能显式设置 | ✅ 通过 | `ssl_verify` 默认 `true`；请求级 `RequestSettings.ssl_verify` 显式覆盖（-k / 设置面板） |
| 7 | 内容安全策略最严 | ✅ 通过 | `tauri.conf.json`：`default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'`——不加载远程资源。`style-src 'unsafe-inline'` 为 Tailwind 运行时注入所需，属已知取舍 |
| 8 | 依赖审计 | ⚠ 部分 | `pnpm audit --prod`：**无已知漏洞**；`cargo audit` 未装 CI（本机未安装 cargo-audit），已列入待办——发布 CI 中补充 |

## 沙箱复测（LP4-11）

`sandbox_security.rs`（13 用例）全部通过，覆盖：

- 越权访问：`require('fs')` / `require('child_process')` 被拒；`fetch` / `XMLHttpRequest` / `WebSocket` / `process` / `window` / `document` / `setTimeout` / `postman` 均不存在于全局
- 限制生效：死循环被超时拦截；数组分配超限被内存上限拦截；`pm.sendRequest` 只能 GET（wiremock 佐证）
- API 快照：四个变量作用域、`pm.request` 的 diff 语义（upsert/add/remove）、控制台四级、错误带行列号
- 静态与运行时一致性：静态分析认定不存在的 `pm.test`，运行时确实抛错

## 依赖清单要点

- Rust：tauri 2 / rquickjs 0.15（**不启用 rust-alloc/allocator**，内存上限保持生效）/ reqwest 0.13 / oxc 0.164 / yaml-rust2 / notify / trash
- 前端：react 19 / zustand / codemirror 6 / react-markdown / dnd-kit / tailwindcss 4
- vendor/js（crypto-js/lodash/moment/uuid）以 IIFE 形式编译进二进制，来源固定、带哈希校验由 Git 保障

## 待办

1. CI 补 `cargo audit`（建议 GitHub Actions + `tauri-apps/tauri-action` 时一并跑）。
2. 若未来引入响应体 HTML 预览（如 HTML 响应渲染），必须继续走沙箱 iframe，且不得继承应用 CSP 白名单。
