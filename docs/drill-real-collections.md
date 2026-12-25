# LP5-08 真实集合演练记录

日期：2026-12-25 · 验收标准：没有静默丢失的内容；发现的问题都有结论（修复，或记入已知限制）。

## 演练样本

| 样本 | 说明 | 覆盖形态 |
|------|------|---------|
| `drill-realistic-v21.json` | 模拟真实生产集合（v2.1）：订单中心，含 oauth2 集合认证、集合级 pre-request（用 crypto-js）、3 个文件夹嵌套、urlencoded/raw/formdata/graphql/WS 五种请求体、禁用变量、示例响应、Hawk 请求级认证、本地文件路径、非法字符名 | 生产导出的典型形态 |
| `drill-v20-minimal.json` | v2.0 老版本导出：无 schema 之外的元数据、request 对象无 body | 老工作区导出 |
| `full-collection.json` | LP5-01 的逐行映射 fixture | 映射表全覆盖 |

自动化演练：`crates/lanpostman-core/tests/drill_real_collections.rs`（4 个用例：端到端预览→提交→读回、逐条问题有结论、v2.0 导入、无静默丢失断言）。

## 发现的问题与结论

| # | 发现 | 结论 |
|---|------|------|
| 1 | Postman 的 `event[]`（脚本）与 `response[]`（示例）挂在 **item** 上，不在 `request` 里 | **已修复**：解析时从条目层读取，兼容放在 request 里的少数导出 |
| 2 | 集合级 oauth2 无 accessToken（只有 addTokenTo 等配置） | **符合预期**：`import.auth_unsupported` 警告 + `auth.type: none` + 原始定义保留在 `postman.auth` 字段；报告里提示用户手动补 Bearer |
| 3 | GraphQL 请求体、WebSocket 条目 | **符合预期**：`import.body_unsupported` / `import.item_unsupported` 警告，GraphQL 按无请求体导入，WS 条目跳过；均为 v1 已知限制（技术文档 1.4 声明） |
| 4 | formdata 的本地绝对路径（`C:\Users\...`） | **已实现约定**：只保留文件名 + `import.file_path_local` 警告，用户需重新选择文件 |
| 5 | 非法文件名字符（`订单/管理`、`临时草稿（勿动）*`） | **已实现约定**：清理为 `-` 并记 `import.name_changed` 提示 |
| 6 | 集合/请求上的 Tests 脚本 | **符合预期**：原文保留 + `script.tests_not_executed` / `script.collection_not_executed` 警告；lanpostman 的断言用提取/断言规则（产品差异） |
| 7 | 集合 pre-request 用 `require('crypto-js')` | **符合预期**：内置库白名单内，正常导入；`pm.test`/`postman.*` 等 API 由静态分析（LP5-03）逐条报告 `script.unsupported_api`（第 3 个演练用例覆盖） |
| 8 | 禁用变量 | **符合预期**：丢弃 + `import.variable_disabled` 提示（设计如此） |
| 9 | 重复导入同一集合 | **已实现约定**：目标目录追加序号（`订单中心 (Production) 2`），已有文件永不覆盖 |
| 10 | `{{$guid}}` 动态变量 | **符合预期**：在支持清单内（`vars::dynamic`），直接可用；清单之外的会告警 |

## 未覆盖形态（诚实声明）

- Postman v2.1 的 `protocolProfileBehavior`（忽略，设计如此）；`proxy` 配置（未导入，存于 extra 原文）。
- 真实的 `*.postman_collection.json` 手工导出文件尚未人肉跑过——LP5-05 界面完成后用真实导出再验一轮（记录在此文件追加）。

## 结论

三份样本端到端导入成功，所有不兼容内容均有警告且原文保留，无静默丢失。发现的 2 个解析 bug（event/response 位置）已修复并有回归测试。
