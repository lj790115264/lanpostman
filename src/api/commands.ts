/**
 * IPC 命令包装（技术文档 7.2 的命令表）。全部命令在此集中，
 * 组件不得直接调 invoke。
 */

import { invoke } from './client'
import type {
  CollectionMetaDoc,
  CurlImport,
  DocumentData,
  DocumentRead,
  EffectiveAuthView,
  EffectiveScripts,
  EffectiveVariables,
  FolderMetaDoc,
  HistoryEntry,
  ImportEnvResult,
  ImportPlan,
  ImportReport,
  RequestDoc,
  RunInput,
  ScriptIssue,
  Settings,
  WorkspaceSnapshot,
  WorkspaceUi,
} from './types'

// ---------- 工作区 ----------

export const openWorkspace = (path: string) =>
  invoke<WorkspaceSnapshot>('open_workspace', { path })

export const rescanWorkspace = () => invoke<WorkspaceSnapshot>('rescan_workspace')

export const listRecentWorkspaces = () => invoke<string[]>('list_recent_workspaces')

export const createCollection = (name: string) =>
  invoke<string>('create_collection', { name })

export const createFolder = (parentDir: string, name: string) =>
  invoke<string>('create_folder', { parentDir, name })

export const createRequest = (dir: string, name: string) =>
  invoke<string>('create_request', { dir, name })

export const selectEnvironment = (name: string | null) =>
  invoke<void>('select_environment', { name })

// ---------- 文件操作（LP3-01） / 顺序（LP3-02） / 界面状态（LP3-10） ----------

export const renameNode = (path: string, newName: string) =>
  invoke<string>('rename_node', { path, newName })

export const deleteNode = (path: string) => invoke<void>('delete_node', { path })

export const moveNode = (path: string, targetDir: string) =>
  invoke<string>('move_node', { path, targetDir })

export const copyCollection = (path: string, newName: string) =>
  invoke<string>('copy_collection', { path, newName })

export const reorder = (dirPath: string, order: string[]) =>
  invoke<void>('reorder', { dirPath, order })

export const resetOrder = (dirPath: string) => invoke<void>('reset_order', { dirPath })

export const loadWorkspaceUi = (path: string) => invoke<WorkspaceUi>('load_workspace_ui', { path })

export const saveWorkspaceUi = (path: string, ui: WorkspaceUi) =>
  invoke<void>('save_workspace_ui', { path, ui })

// ---------- 继承呈现（LP3-06） ----------

export const getEffectiveAuth = (requestPath: string) =>
  invoke<EffectiveAuthView>('get_effective_auth', { requestPath })

// ---------- 文档 ----------

export const readDocument = (path: string) => invoke<DocumentRead>('read_document', { path })

export const readDocumentRaw = (path: string) => invoke<string>('read_document_raw', { path })

export const writeDocument = (path: string, data: DocumentData, expectedMtime?: number) =>
  invoke<number>('write_document', { path, data, expectedMtime })

// ---------- 环境与变量 ----------

export const createEnvironment = (name: string) => invoke<string>('create_environment', { name })

export const renameEnvironment = (oldName: string, newName: string) =>
  invoke<string>('rename_environment', { old: oldName, new: newName })

export const deleteEnvironment = (name: string) => invoke<void>('delete_environment', { name })

export const copyEnvironment = (src: string, newName: string) =>
  invoke<string>('copy_environment', { src, newName })

export const getEffectiveVariables = (requestPath?: string) =>
  invoke<EffectiveVariables>('get_effective_variables', { requestPath: requestPath ?? null })

export const persistOverlay = (
  scope: 'environment' | 'collection' | 'global',
  options?: { envName?: string; key?: string; collectionDir?: string },
) =>
  invoke<number>('persist_overlay', {
    scope,
    envName: options?.envName ?? null,
    key: options?.key ?? null,
    collectionDir: options?.collectionDir ?? null,
  })

export const clearOverlay = () => invoke<void>('clear_overlay', { scope: null })

// ---------- 发送 ----------

export const startRun = (input: RunInput) => invoke<number>('start_run', { input })

export const cancelRun = (runId: number) => invoke<void>('cancel_run', { runId })

export const getRun = (runId: number) => invoke<RunResultOrNull>('get_run', { runId })

type RunResultOrNull = import('./types').RunResult | null

export const getResponseBody = (runId: number) => invoke<number[]>('get_response_body', { runId })

export const saveResponseBody = (runId: number, path: string) =>
  invoke<void>('save_response_body', { runId, path })

// ---------- 历史（LP2-19） ----------

export const listHistory = (limit = 50, offset = 0) =>
  invoke<HistoryEntry[]>('list_history', { limit, offset })

export const deleteHistory = (ids: number[]) =>
  invoke<number>('delete_history', { ids })

export const clearHistory = () => invoke<number>('clear_history')

// ---------- 导入（LP2-20） ----------

export const parseCurl = (text: string) => invoke<CurlImport>('parse_curl', { text })

// ---------- 导入与导出（LP5-02/04/05/07） ----------

export const importPreview = (workspaceRoot: string, json: string) =>
  invoke<ImportPlan>('import_preview', { workspaceRoot, json })

export const importCommit = (plan: ImportPlan) => invoke<ImportReport>('import_commit', { plan })

export const importPostmanEnvironment = (workspaceRoot: string, json: string) =>
  invoke<ImportEnvResult>('import_postman_environment', { workspaceRoot, json })

export const exportPostmanEnvironment = (path: string) =>
  invoke<string>('export_postman_environment', { path })

export const exportCurl = (doc: RequestDoc) => invoke<string>('export_curl', { doc })

export const analyzeScript = (source: string) => invoke<ScriptIssue[]>('analyze_script', { source })

export const getEffectiveScripts = (workspaceRoot: string, requestPath: string) =>
  invoke<EffectiveScripts>('get_effective_scripts', { workspaceRoot, requestPath })

export const saveTextFile = (path: string, content: string) =>
  invoke<void>('save_text_file', { path, content })

// ---------- 设置（LP2-21） ----------

export const getSettings = () => invoke<Settings>('get_settings')

export const saveSettings = (data: Settings) => invoke<void>('save_settings', { newSettings: data })

// ---------- 类型守卫 ----------

export function isRequestDoc(data: DocumentData): data is { kind: 'request' } & RequestDoc {
  return data.kind === 'request'
}

export function isMetaDoc(
  data: DocumentData,
): data is ({ kind: 'collection' } & CollectionMetaDoc) | ({ kind: 'folder' } & FolderMetaDoc) {
  return data.kind === 'collection' || data.kind === 'folder'
}
