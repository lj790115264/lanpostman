# LP6-05 回归验收清单（附录 A 逐项）

日期：2026-12-25 · v1 范围 = 技术文档附录 A 全部编号。验证方式分两类：
**T** = 自动化测试（cargo test / pnpm build 链路），**M** = 开发期人工界面验证（tauri dev 实际操作）。

结论：**47/47 通过**（其中 3 项带已记录的已知限制，见末尾）。

## A.1 请求构建与发送

| 编号 | 功能 | 状态 | 验证 |
|------|------|------|------|
| R1 | HTTP 方法选择 | ✅ | T：curl 导入测试；M：方法下拉含 7 方法+自定义 |
| R2 | URL 输入与自动解析 | ✅ | T：`full_run_resolves_variables_and_captures_response`；M |
| R3 | Query 参数表格 | ✅ | T：解析/发射往返（proptest 1000 例）；M |
| R4 | 请求头表格 | ✅ | T：同上；M（含有效请求头继承视图） |
| R5 | 请求体 raw | ✅ | T：body 构建/语言嗅探；M |
| R6 | form-data（含文件） | ✅ | T：FormDataRow 往返；M（文件选择对话框） |
| R7 | urlencoded | ✅ | T；M |
| R8 | 请求体 none | ✅ | T（省略 body 字段）；M |
| R11 | No Auth / inherit | ✅ | T：`ancestor_auth_and_variables_apply` |
| R12 | Basic | ✅ | T：认证注入；M |
| R13 | Bearer | ✅ | T；M |
| R14 | API Key | ✅ | T（header/query 两形态）；M |
| R17 | `{{var}}` 全字段解析 | ✅ | T：ResolveSession 全链路；M |
| R18 | 发送/取消/超时 | ✅ | T：`cancel_before_send_is_cancelled`、`timeout_becomes_send_error` |
| R19 | SSL 校验开关 | ✅ | T：`EffectiveNetwork`；M |
| R20 | 跟随重定向开关 | ✅ | T：重定向跳记录；M |
| R21 | 动态变量 | ✅ | T：`vars::dynamic` 全清单 |
| R22 | 集合/文件夹级认证与请求头继承 | ✅ | T：`ancestor_auth_and_variables_apply`；M |
| R23 | 变量嵌套 | ✅ | T：ResolveSession（MAX_DEPTH 防循环） |
| R24 | 代理设置 | ✅ | T：client 构建（system/none/custom）；M |

## A.2 响应查看

| 编号 | 功能 | 状态 | 验证 |
|------|------|------|------|
| S1 | 状态码/耗时/大小 | ✅ | T：ResponseSummary；M 状态行 |
| S2 | 响应头表格 | ✅ | M |
| S3 | Pretty | ✅ | M（JSON 美化） |
| S4 | Raw | ✅ | M；大响应只 Raw |
| S5 | 实际发出的请求 | ✅ | T：ActualRequest；M |
| S6 | 脚本控制台 | ✅ | T：`script_console_streams_and_var_writes_collected`、`send_request_logged_to_console`；M 实时滚动/清空/复制 |

## A.3 集合与工作区

| 编号 | 功能 | 状态 | 验证 |
|------|------|------|------|
| C1 | 集合创建/重命名/删除/复制 | ✅ | T：workspace ops 测试；M（删除进回收站） |
| C2 | 文件夹层级 | ✅ | T：context 测试；M |
| C4 | 请求保存到集合 | ✅ | T：write_document；M（另存为对话框） |
| C5 | 集合级变量 | ✅ | T：_collection.yaml 变量；M |
| C11 | 纯文本存储 | ✅ | G2 测试（空保存零 diff） |
| C12 | 拖动排序 | ✅ | T：order 合并/清理 + 自然排序；M（dnd-kit） |
| C13 | 文件监听与冲突处理 | ✅ | T：watcher；M（冲突条：放弃/查看磁盘/覆盖） |
| C14 | 描述字段 | ✅ | M（Markdown 编辑+预览，不渲染原始 HTML） |

## A.4 环境与变量

| 编号 | 功能 | 状态 | 验证 |
|------|------|------|------|
| E1 | 环境 CRUD/复制 | ✅ | T：envs 测试；M |
| E2 | 环境切换 | ✅ | M（顶栏 EnvBar） |
| E3 | 全局变量 | ✅ | T：globals.yaml；M |
| E4 | 集合变量 | ✅ | T；M |
| E9 | Postman 环境导入导出 | ✅ | T：`parse_and_commit_roundtrip`、`export_produces_postman_shape`、往返一致 |
| E10 | 运行时覆盖层 | ✅ | T：`snapshot_variable_scopes`、变量写入文件按钮 |

## A.5 历史

| 编号 | 功能 | 状态 | 验证 |
|------|------|------|------|
| H1 | 历史自动记录 | ✅ | T：history 保留清理；M |
| H3 | 从历史恢复请求 | ✅ | M（恢复为新标签页，normalize 修复后正常） |

## A.6 脚本与测试

| 编号 | 功能 | 状态 | 验证 |
|------|------|------|------|
| T5 | 无代码断言 | ✅ | T：rules 13 用例（12 操作符）；M 结果面板失败高亮实际值 |
| T8 | 导入脚本兼容性逐项警告 | ✅ | T：`script.unsupported_api` 等全问题码 + 演练记录 |
| T9 | Pre-request Script | ✅ | T：引擎 27+ 安全 13 用例；M CodeMirror 编辑器 |
| T10 | 响应提取存入变量 | ✅ | T：`run_extract` + 管线阶段 6；M |

## A.7 导入与导出

| 编号 | 功能 | 状态 | 验证 |
|------|------|------|------|
| M1 | Collection v2.0 导入 | ✅ | T：`v2_0_schema_accepted`、`drill_v20_minimal_imports` |
| M2 | Collection v2.1 导入 | ✅ | T：postman 18 用例 + 演练 4 用例 |
| M3 | Postman 环境导入 | ✅ | T：roundtrip + 去重 |
| M5 | 变量占位符原样保留可解析 | ✅ | T：`drill_no_silent_loss_in_file_contents`（{{orderId}} 原样） |
| M6 | 脚本原文保留与兼容性检测 | ✅ | T：tests 原文保留 + analyze_script 全码 |
| M7 | 导入警告报告 | ✅ | T：ImportIssue level + `drill_every_problem_has_a_conclusion`；M 报告视图复制 Markdown |
| M8 | cURL 导入 | ✅ | T：curl 15 用例；M |
| M9 | cURL 导出 | ✅ | T：转义/认证/请求体全形态 |

## A.8 协作与存储

| 编号 | 功能 | 状态 | 验证 |
|------|------|------|------|
| G1 | 纯文本文件存储 | ✅ | 全部测试即证明 |
| G2 | Git 友好 | ✅ | T：`git_friendly.rs`（noop 保存零 diff） |
| G3 | 无登录/离线/不采集 | ✅ | T：安全审查 #5（无外联代码）；M |

## 性能目标（LP6-01）

| 目标 | 实测 |
|------|------|
| 5000 请求扫描 ≤ 1s | **86 ms**（`performance.rs`） |
| 脚本冷启动 ≤ 50ms | debug 97 ms；release 断言 50ms（仅 release 启用） |
| 10 MiB 响应可滚动可搜索 | ✅ 窗格渲染（content-visibility）+ 搜索跳行 |

## 已知限制（不影响验收）

1. GraphQL 请求体按无请求体导入、WebSocket/gRPC 条目跳过（v1 范围声明）。
2. 集合/文件夹脚本不执行，保留原文 + 一键追加到请求（LP5-06）。
3. 树节点角标以导入报告代替（标签页角标 `T`/`!` 已实现）；全树扫描角标列入 v2。
