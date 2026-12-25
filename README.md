# lanpostman

一个开源的 Postman 替代品。桌面应用（Tauri 2 + Rust），把集合、请求、环境以**纯文本 YAML 文件**存放在你自己的目录（通常是 Git 仓库）里，由 Git 负责同步与协作。

**无需登录 · 离线运行 · 不采集数据**

## 特性

- **纯文本存储**：一个请求一个 YAML 文件，diff 可读，没有二进制文件，不依赖云同步
- **完整的请求能力**：URL / 参数 / 请求头 / 请求体（raw / form-data / urlencoded）/ 认证（Basic / Bearer / API Key）/ 代理 / SSL 校验
- **变量系统**：`{{变量}}` 在 URL、头、体、认证中解析；环境 / 集合 / 全局三层；运行时覆盖层；动态变量（`{{$timestamp}}` 等）
- **继承**：集合级、文件夹级认证与请求头，请求可继承
- **Pre-request Script**：JavaScript 沙箱（QuickJS），`pm.*` API、内置库（crypto-js / lodash / moment / uuid）、`pm.sendRequest`；带超时与内存上限
- **无代码断言与提取**：JSONPath 提取响应存入变量、12 种操作符的断言规则，结果面板逐条显示实际值
- **导入迁移**：Postman Collection v2.0 / v2.1、Postman 环境导入导出、cURL 导入导出；不兼容内容**原文保留并逐项警告**，绝不静默丢弃
- **Git 友好**：保存是字节级稳定输出，空保存零 diff；文件监听与冲突处理
- **响应体验**：实时脚本控制台、断言结果面板、大响应体窗格渲染（可滚动可搜索）、历史记录与恢复

## 快速上手

### 安装与运行（开发）

前置：Rust 1.90+、Node 22+、pnpm 12、WebView2（Windows）

```bash
pnpm install
pnpm tauri dev
```

### 三步发出第一个请求

1. 打开 lanpostman，点左上角「打开工作区」，选择一个**空文件夹**（或任何含集合的文件夹）
2. 点侧边栏「+ 集合」创建集合，再在集合上右键新建请求（或从顶栏「导入」粘贴一条 cURL 命令 / Postman 集合）
3. 填 URL，点「发送」（Ctrl+Enter）——响应区看结果，「控制台」看脚本输出，「断言结果」看校验

### 文件格式

工作区目录结构：

```
工作区/
├── environments/       # 环境：environments/<名称>.yaml
├── 我的集合/            # 一个集合一个目录
│   ├── _collection.yaml # 集合元数据（变量/认证/脚本/顺序）
│   ├── 登录.yaml        # 一个请求一个文件
│   └── 用户管理/        # 一层文件夹一个目录
│       ├── _folder.yaml
│       └── 创建用户.yaml
└── ...
```

请求文件示例：

```yaml
type: request
version: 1
method: POST
url: "{{baseUrl}}/users"
headers:
  - key: Content-Type
    value: application/json
body:
  mode: raw
  raw:
    language: json
    text: '{"name": "{{name}}"}'
extract:
  - jsonPath: $.data.id
    variable: orderId
    scope: environment
assert:
  - target: status
    op: eq
    value: "201"
```

完整规范见 [docs/technical-design.md](docs/technical-design.md) 第 5 章（文件格式）与第 6 章（核心模块）。

## 从 Postman 迁移

1. Postman 里导出集合（Collection v2.1）与环境文件
2. lanpostman 顶栏「导入」→「Postman 集合」→ 选择导出的 JSON → 预览文件树与警告 → 确认导入
3. 不兼容的内容（GraphQL 请求体、WebSocket 条目、oauth1/digest 认证等）**原文保留**在文档的 `postman.*` 字段里，报告逐条提示
4. 导入后 Tests 脚本保留原文（标 `T` 角标），兼容性检测由静态分析逐条给出可执行的替代建议

已知限制（v1）：GraphQL 请求体按无请求体导入、WebSocket/gRPC 条目跳过、集合/文件夹脚本不执行（可一键追加到请求）、Tests 不执行。

## 构建

```bash
pnpm tauri build   # 产出各平台安装包（本仓库已验证 Windows NSIS/MSI）
```

三平台配置已就绪（图标/安装包目标为 `all`），Windows 之外的平台构建未在 CI 验证。

## 文档

- [技术设计](docs/technical-design.md) — 架构、文件格式规范、模块设计、安全模型
- [任务拆分](docs/task-breakdown.md) — 74 项任务清单与完成状态
- [安全审查](docs/security-review.md) — 9.3 清单逐项结论
- [真实集合演练](docs/drill-real-collections.md) — Postman 导入演练记录
- [验收清单](docs/acceptance.md) — 附录 A 功能编号逐项验收

## 许可

MIT
