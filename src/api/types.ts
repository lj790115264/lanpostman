/**
 * IPC 类型（技术文档 7.1、7.2）。
 *
 * 与 Rust 侧 serde 输出一一对应（camelCase）；正式 ts-rs 生成待
 * 界面稳定后接入，当前为手写契约。带 `[key: string]: unknown` 的
 * 类型用于保留未知字段（serde flatten 的 extra），保证写回无损。
 */

// ---------- 错误 ----------

export type ErrorCode =
  | 'INVALID_NAME'
  | 'ALREADY_EXISTS'
  | 'NOT_FOUND'
  | 'PARSE_ERROR'
  | 'VALIDATION'
  | 'CONFLICT'
  | 'IO_ERROR'
  | 'CANCELLED'
  | 'TIMEOUT'
  | 'SCRIPT_ERROR'
  | 'UNSUPPORTED'
  | 'INTERNAL'

export interface IpcError {
  code: ErrorCode
  message: string
  details?: unknown
}

export interface AppReadyEvent {
  version: string
}

// ---------- 文档模型（技术文档第 5 章） ----------

export interface ParseIssue {
  code: string
  path: string
  message: string
}

export interface KeyValueRow {
  key: string
  value: string
  disabled?: boolean
  description?: string
  [k: string]: unknown
}

export type AuthType = 'inherit' | 'none' | 'basic' | 'bearer' | 'apikey'
export type ApiKeyIn = 'header' | 'query'

export interface Auth {
  type: AuthType
  basic?: { username: string; password: string }
  bearer?: { token: string }
  apikey?: { key: string; value: string; in: ApiKeyIn }
  [k: string]: unknown
}

export type BodyMode = 'none' | 'raw' | 'urlencoded' | 'form-data'
export type RawLanguage = 'json' | 'xml' | 'text' | 'html' | 'javascript'

export interface Body {
  mode: BodyMode
  raw?: { language: RawLanguage; text: string }
  urlencoded?: KeyValueRow[]
  formData?: FormDataRow[]
  [k: string]: unknown
}

export interface FormDataRow {
  key: string
  type: 'text' | 'file'
  value?: string
  src?: string
  disabled?: boolean
  description?: string
  [k: string]: unknown
}

export type ExtractScope = 'environment' | 'collection' | 'global'

export interface ExtractRule {
  jsonPath: string
  variable: string
  scope: ExtractScope
  overwrite?: boolean
  [k: string]: unknown
}

export type AssertTarget = 'status' | 'header' | 'body' | 'time'
export type AssertOp =
  | 'eq'
  | 'neq'
  | 'lt'
  | 'lte'
  | 'gt'
  | 'gte'
  | 'exists'
  | 'notExists'
  | 'contains'
  | 'notContains'
  | 'matches'
  | 'type'

export interface AssertRule {
  target: AssertTarget
  op: AssertOp
  value: string
  jsonPath?: string
  header?: string
  name?: string
  [k: string]: unknown
}

export interface RequestSettings {
  timeout?: number
  followRedirects?: boolean
  sslVerify?: boolean
}

export interface RequestDoc {
  type: 'request'
  version: number
  method: string
  url: string
  query: KeyValueRow[]
  headers: KeyValueRow[]
  auth?: Auth
  body?: Body
  preRequest?: string
  tests?: string
  extract: ExtractRule[]
  assert: AssertRule[]
  description?: string
  settings?: RequestSettings
  [k: string]: unknown
}

/** 集合元数据（技术文档 5.3）。 */
export interface CollectionMetaDoc {
  type: 'collection'
  version: number
  description?: string
  variables: Record<string, string>
  auth?: Auth
  headers: KeyValueRow[]
  preRequest?: string
  tests?: string
  order: string[]
  [k: string]: unknown
}

/** 文件夹元数据（技术文档 5.4）。 */
export interface FolderMetaDoc {
  type: 'folder'
  version: number
  description?: string
  auth?: Auth
  headers: KeyValueRow[]
  preRequest?: string
  tests?: string
  order: string[]
  [k: string]: unknown
}

export type MetaDoc = CollectionMetaDoc | FolderMetaDoc

/** 有效认证视图（LP3-06，凭据不做变量替换）。 */
export interface EffectiveAuthView {
  auth: Auth
  headers: [string, string][]
}

// ---------- 文档读写 ----------

export type DocKind = 'request' | 'collection' | 'folder' | 'environment' | 'global'

export type DocumentData =
  | ({ kind: 'request' } & RequestDoc)
  | ({ kind: 'collection' } & Record<string, unknown>)
  | ({ kind: 'folder' } & Record<string, unknown>)
  | ({ kind: 'environment' } & Record<string, unknown>)

export interface DocumentRead {
  kind: DocKind
  data: DocumentData
  mtime: number
  issues: ParseIssue[]
}

// ---------- 工作区快照 ----------

export interface RequestNode {
  kind: 'request'
  name: string
  path: string
}

export interface FolderNode {
  kind: 'folder'
  name: string
  path: string
  children: TreeNode[]
}

export type TreeNode = FolderNode | RequestNode

export interface CollectionNode {
  name: string
  path: string
  children: TreeNode[]
}

export interface EnvironmentRef {
  name: string
  path: string
}

export interface WorkspaceSnapshot {
  root: string
  collections: CollectionNode[]
  environments: EnvironmentRef[]
}

/** 工作区界面状态（LP3-10，随 workspaces.json 持久化）。 */
export interface WorkspaceUi {
  selectedEnvironment?: string | null
  expandedPaths: string[]
  openTabPaths: string[]
}

/** 文件监听事件（LP3-03，技术文档 7.3）。 */
export interface WorkspaceChangedEvent {
  kind: 'structure' | 'content'
  paths: string[]
}

// ---------- 变量 ----------

export type VarSource = 'overlay' | 'environment' | 'collection' | 'global'

export interface VarEntry {
  value: string
  source: VarSource
}

export type EffectiveVariables = Record<string, VarEntry>

// ---------- 发送 ----------

export type RunOutcomeKind = 'ok' | 'sendError' | 'cancelled' | 'scriptError'

export interface RunInput {
  request: RequestDoc
  requestPath?: string
  environment?: string
  workspaceRoot?: string
}

export interface ActualRequest {
  method: string
  url: string
  headers: [string, string][]
  bodyKind: string
  bodyPreview?: string
}

export interface RedirectHop {
  status: number
  location: string
}

export interface ResponseSummary {
  status: number
  reason: string
  httpVersion: string
  headers: [string, string][]
  redirectHops: RedirectHop[]
  firstByteMs: number
  totalMs: number
  headerBytes: number
  bodyBytes: number
  bodyTruncated: boolean
  contentType?: string
  isBinary: boolean
}

export interface ConsoleEntry {
  level: string
  text: string
  atMs: number
}

/** 脚本写入的变量（LP4-09）。value 缺失表示脚本删除了该变量。 */
export interface VarWrite {
  scope: 'environment' | 'collection' | 'global'
  key: string
  value?: string
}

export interface RunResult {
  outcome: RunOutcomeKind
  error?: string
  actualRequest: ActualRequest
  response?: ResponseSummary
  issues: { kind: string; name: string }[]
  console: ConsoleEntry[]
  extracts: { variable: string; ok: boolean; error?: string }[]
  assertions: { name?: string; ok: boolean; actual?: string; message?: string }[]
  varWrites?: VarWrite[]
}

export interface RunDoneEvent {
  runId: number
  result: RunResult
}

export interface RunProgressEvent {
  runId: number
  kind: 'progress'
  receivedBytes: number
}

/** 控制台实时条目（LP4-09，技术文档 7.3 `run://event` kind=console）。 */
export interface RunConsoleEvent {
  runId: number
  kind: 'console'
  level: string
  text: string
  atMs: number
}

export type RunStreamEvent = RunProgressEvent | RunConsoleEvent

// ---------- 历史（LP2-19） ----------

export interface HistoryResponse {
  status: number
  totalMs: number
  bodyBytes: number
}

export interface HistoryEntry {
  id: number
  time: string
  requestPath?: string
  request: RequestDoc
  method: string
  url: string
  environment?: string
  response?: HistoryResponse
  runId: number
}

// ---------- cURL 导入（LP2-20） ----------

export interface CurlImport {
  doc: RequestDoc
  issues: ParseIssue[]
}

// ---------- 导入与导出（LP5-02/04/05/07） ----------

export type ImportLevel = 'info' | 'warning' | 'error'

export interface ImportIssue {
  code: string
  path: string
  message: string
  level: ImportLevel
}

export interface PlanFile {
  path: string
  kind: 'collection' | 'folder' | 'request'
  renamedFrom?: string
  content: string
}

export interface ImportPlan {
  targetDir: string
  collectionName: string
  files: PlanFile[]
  issues: ImportIssue[]
}

export interface WrittenFile {
  path: string
  renamedFrom?: string
}

export interface ImportReport {
  written: WrittenFile[]
  issues: ImportIssue[]
}

export interface ImportEnvResult {
  path: string
  name: string
  issues: ImportIssue[]
}

/** 脚本静态分析结果（LP5-03）。 */
export interface ScriptIssue {
  code: string
  level: ImportLevel
  line: number
  column: number
  snippet: string
  message: string
}

/** 祖先链上的脚本（LP5-06）。 */
export interface EffectiveScripts {
  preRequests: { dir: string; name: string; source: string }[]
}

// ---------- 设置（LP2-21，技术文档 6.12） ----------

export interface Settings {
  network: {
    timeout: number
    followRedirects: boolean
    maxRedirects: number
    sslVerify: boolean
    customCaPems: string[]
    proxyMode: 'system' | 'none' | 'custom'
    proxyUrl: string
    maxResponseBytes: number
  }
  script: { scriptTimeoutMs: number; scriptMemoryMb: number }
  editor: { autosave: boolean; autosaveDelayMs: number }
  history: { enabled: boolean; maxEntries: number; maxAgeDays: number }
  ui: { language: string; fontSize: number }
  [k: string]: unknown
}
