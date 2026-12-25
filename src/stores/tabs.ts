import { create } from 'zustand'
import * as api from '../api/commands'
import { normalizeMetaDoc, normalizeRequestDoc } from '../api/normalize'
import type {
  CollectionMetaDoc,
  DocumentData,
  FolderMetaDoc,
  IpcError,
  MetaDoc,
  ParseIssue,
  RequestDoc,
} from '../api/types'

export interface RequestTab {
  kind: 'request'
  id: string
  /** 已保存的请求文件路径；未保存（新建/导入）为空。 */
  path?: string
  title: string
  doc: RequestDoc
  /** 记录的磁盘修改时间（写回时的冲突依据）。 */
  mtime?: number
  dirty: boolean
  issues: ParseIssue[]
  /** 文件已删除 / 读取失败等信息。 */
  error?: string
  conflict: boolean
}

/** 集合 / 文件夹元数据编辑标签页（LP3-05）。 */
export interface MetaTab {
  kind: 'meta'
  id: string
  /** 集合或文件夹的目录路径。 */
  path: string
  metaKind: 'collection' | 'folder'
  title: string
  doc: MetaDoc
  mtime?: number
  dirty: boolean
  conflict: boolean
  error?: string
}

export type Tab = RequestTab | MetaTab

interface TabsStore {
  tabs: Tab[]
  activeId: string | null
  saveError: Record<string, string>

  active: () => Tab | undefined
  openByPath: (path: string) => Promise<void>
  /** 打开集合 / 文件夹的元数据编辑（LP3-05）。 */
  openMeta: (dirPath: string) => Promise<void>
  openNew: () => void
  /** 打开未落盘的请求（历史恢复、cURL 导入）。返回标签页 id。 */
  openFromDoc: (doc: RequestDoc, title: string, error?: string) => string
  /** 另存为：写入指定集合目录。 */
  saveAs: (id: string, dir: string, name: string) => Promise<void>
  close: (id: string) => void
  setActive: (id: string) => void
  /** 请求文档的编辑补丁（仅请求标签页）。 */
  update: (id: string, patch: Partial<RequestDoc>) => void
  /** 元数据文档的编辑补丁（仅元数据标签页）。 */
  updateMeta: (id: string, patch: Partial<MetaDoc>) => void
  save: (id: string) => Promise<void>
  setConflict: (id: string, conflict: boolean) => void
  discardChanges: (id: string) => Promise<void>
  /** 文件监听：外部内容变更。脏标签页标冲突，干净的直接重载。 */
  handleExternalChange: (paths: string[]) => void
  /** 路径重映射（重命名后调用）。 */
  remapPath: (oldPath: string, newPath: string, newTitle: string) => void
}

let nextUntitled = 1

export const useTabsStore = create<TabsStore>()((set, get) => ({
  tabs: [],
  activeId: null,
  saveError: {},

  active: () => get().tabs.find((t) => t.id === get().activeId),

  openByPath: async (path) => {
    // 已经打开的切过去
    const existing = get().tabs.find((t) => t.path === path)
    if (existing) {
      set({ activeId: existing.id })
      return
    }
    try {
      const read = await api.readDocument(path)
      if (!api.isRequestDoc(read.data)) return
      const doc: RequestDoc = normalizeRequestDoc(read.data)
      const { mtime, issues } = read
      const title = path.split(/[\\/]/).pop()?.replace(/\.yaml$/, '') ?? path
      const id = `tab-${path}`
      set((s) => ({
        tabs: [
          ...s.tabs.filter((t) => t.id !== id),
          {
            kind: 'request',
            id,
            path,
            title,
            doc,
            mtime,
            issues,
            dirty: false,
            conflict: false,
          },
        ],
        activeId: id,
        saveError: { ...s.saveError, [id]: '' },
      }))
    } catch (e) {
      const err = e as IpcError
      const id = `tab-${path}`
      const title = path.split(/[\\/]/).pop()?.replace(/\.yaml$/, '') ?? path
      set((s) => ({
        tabs: [
          ...s.tabs.filter((t) => t.id !== id),
          {
            kind: 'request',
            id,
            path,
            title,
            doc: emptyDoc(),
            dirty: false,
            issues: [],
            conflict: false,
            error: `${err.message}`,
          },
        ],
        activeId: id,
      }))
    }
  },

  openMeta: async (dirPath) => {
    const existing = get().tabs.find((t) => t.path === dirPath)
    if (existing) {
      set({ activeId: existing.id })
      return
    }
    const metaFile = `${dirPath}${dirPath.includes('\\') ? '\\' : '/'}_collection.yaml`
    try {
      const read = await api.readDocument(metaFile)
      const doc: MetaDoc = normalizeMetaDoc(
        read.data.kind === 'collection'
          ? (read.data as unknown as CollectionMetaDoc)
          : (read.data as unknown as FolderMetaDoc),
      )
      const metaKind = read.data.kind === 'collection' ? 'collection' : 'folder'
      const title = dirPath.split(/[\\/]/).pop() ?? dirPath
      const id = `dir-${dirPath}`
      set((s) => ({
        tabs: [
          ...s.tabs.filter((t) => t.id !== id),
          {
            kind: 'meta',
            id,
            path: dirPath,
            metaKind,
            title,
            doc,
            mtime: read.mtime,
            dirty: false,
            conflict: false,
          },
        ],
        activeId: id,
        saveError: { ...s.saveError, [id]: '' },
      }))
    } catch (e) {
      const err = e as IpcError
      // 没有 _collection.yaml 的文件夹：打开空的文件夹编辑器
      if (err.code === 'PARSE_ERROR') {
        set((s) => ({
          tabs: [
            ...s.tabs,
            {
              kind: 'meta',
              id: `dir-${dirPath}`,
              path: dirPath,
              metaKind: 'folder' as const,
              title: dirPath.split(/[\\/]/).pop() ?? dirPath,
              doc: emptyFolderDoc(),
              dirty: true,
              conflict: false,
              error: `元数据解析失败：${err.message}`,
            },
          ],
          activeId: `dir-${dirPath}`,
        }))
      } else {
        // NOT_FOUND：文件夹还没有元数据文件，按需创建（技术文档 5.4）
        if (err.code === 'NOT_FOUND') {
          set((s) => ({
            tabs: [
              ...s.tabs,
              {
                kind: 'meta',
                id: `dir-${dirPath}`,
                path: dirPath,
                metaKind: 'folder' as const,
                title: dirPath.split(/[\\/]/).pop() ?? dirPath,
                doc: emptyFolderDoc(),
                dirty: true,
                conflict: false,
              },
            ],
            activeId: `dir-${dirPath}`,
          }))
        } else {
          throw err
        }
      }
    }
  },

  openNew: () => {
    const id = `untitled-${nextUntitled++}`
    set((s) => ({
      tabs: [
        ...s.tabs,
        {
          kind: 'request',
          id,
          title: '未命名请求',
          doc: emptyDoc(),
          dirty: true,
          issues: [],
          conflict: false,
        },
      ],
      activeId: id,
    }))
  },

  openFromDoc: (doc, title, error) => {
    const id = `doc-${nextUntitled++}`
    set((s) => ({
      tabs: [
        ...s.tabs,
        {
          kind: 'request',
          id,
          title,
          doc: normalizeRequestDoc(doc),
          dirty: true,
          issues: [],
          conflict: false,
          error,
        },
      ],
      activeId: id,
    }))
    return id
  },

  saveAs: async (id, dir, name) => {
    const tab = get().tabs.find((t) => t.id === id)
    if (!tab || tab.kind !== 'request') return
    try {
      const path = await api.createRequest(dir, name)
      const newMtime = await api.writeDocument(path, { kind: 'request', ...tab.doc })
      set((s) => ({
        tabs: s.tabs.map((t) =>
          t.id === id && t.kind === 'request'
            ? { ...t, path, title: name, mtime: newMtime, dirty: false }
            : t,
        ),
        saveError: { ...s.saveError, [id]: '' },
      }))
    } catch (e) {
      set((s) => ({ saveError: { ...s.saveError, [id]: (e as IpcError).message } }))
      throw e
    }
  },

  close: (id) => {
    set((s) => {
      const tabs = s.tabs.filter((t) => t.id !== id)
      const activeId = s.activeId === id ? (tabs[tabs.length - 1]?.id ?? null) : s.activeId
      const saveError = { ...s.saveError }
      delete saveError[id]
      return { tabs, activeId, saveError }
    })
  },

  setActive: (id) => set({ activeId: id }),

  update: (id, patch) => {
    set((s) => ({
      tabs: s.tabs.map((t) =>
        t.id === id && t.kind === 'request'
          ? { ...t, doc: { ...t.doc, ...patch }, dirty: true }
          : t,
      ),
    }))
    scheduleAutosave(id)
  },

  updateMeta: (id, patch) => {
    set((s) => ({
      tabs: s.tabs.map((t) =>
        t.id === id && t.kind === 'meta'
          ? { ...t, doc: { ...t.doc, ...patch } as MetaDoc, dirty: true }
          : t,
      ),
    }))
    scheduleAutosave(id)
  },

  save: async (id) => {
    const tab = get().tabs.find((t) => t.id === id)
    if (!tab?.path) return
    try {
      let data: DocumentData
      let target: string
      if (tab.kind === 'request') {
        if (!tab.path) return
        data = { kind: 'request', ...tab.doc }
        target = tab.path
      } else {
        const metaFile =
          tab.path + (tab.path.includes('\\') ? '\\' : '/') +
          (tab.metaKind === 'collection' ? '_collection.yaml' : '_folder.yaml')
        data = { kind: tab.metaKind, ...tab.doc } as DocumentData
        target = metaFile
      }
      const newMtime = await api.writeDocument(target, data, tab.mtime)
      set((s) => ({
        tabs: s.tabs.map((t) => (t.id === id ? { ...t, mtime: newMtime, dirty: false, conflict: false } : t)),
        saveError: { ...s.saveError, [id]: '' },
      }))
    } catch (e) {
      const err = e as IpcError
      if (err.code === 'CONFLICT') {
        set((s) => ({
          tabs: s.tabs.map((t) => (t.id === id ? { ...t, conflict: true } : t)),
        }))
      } else {
        set((s) => ({ saveError: { ...s.saveError, [id]: err.message } }))
      }
    }
  },

  setConflict: (id, conflict) => {
    set((s) => ({
      tabs: s.tabs.map((t) => (t.id === id ? { ...t, conflict } : t)),
    }))
  },

  /** 放弃界面上的修改，采用磁盘版本（冲突流程之一）。 */
  discardChanges: async (id) => {
    const tab = get().tabs.find((t) => t.id === id)
    if (!tab?.path) return
    get().close(id)
    if (tab.kind === 'meta') {
      await get().openMeta(tab.path)
    } else {
      await get().openByPath(tab.path)
    }
  },

  // ---------- LP3-03/04：外部变更与冲突 ----------

  handleExternalChange: (paths) => {
    const norm = (p: string) => p.replace(/[\\/]+/g, '/')
    const affected = paths.map(norm)
    // 脏标签页标冲突；干净的标签页重载
    const toReload: string[] = []
    set((s) => ({
      tabs: s.tabs.map((t) => {
        if (!t.path || !affected.includes(norm(t.path))) return t
        if (t.dirty) {
          return { ...t, conflict: true }
        }
        toReload.push(t.path)
        return t
      }),
    }))
    for (const path of toReload) {
      void api
        .readDocument(path)
        .then((read) => {
          if (!api.isRequestDoc(read.data)) return
          const doc: RequestDoc = normalizeRequestDoc(read.data)
          set((s) => ({
            tabs: s.tabs.map((t) =>
              t.path === path && t.kind === 'request'
                ? {
                    ...t,
                    doc,
                    mtime: read.mtime,
                    issues: read.issues,
                    dirty: false,
                  }
                : t,
            ),
          }))
        })
        .catch(() => {
          // 文件已删除：标错误（结构事件随后会刷新树）
          set((s) => ({
            tabs: s.tabs.map((t) =>
              t.path === path ? { ...t, error: '文件已被删除或移走' } : t,
            ),
          }))
        })
    }
  },

  remapPath: (oldPath, newPath, newTitle) => {
    const norm = (p: string) => p.replace(/[\\/]+/g, '/')
    set((s) => ({
      tabs: s.tabs.map((t) =>
        t.path && norm(t.path) === norm(oldPath)
          ? { ...t, path: newPath, title: newTitle, error: undefined }
          : t,
      ),
    }))
  },
}))

function emptyDoc(): RequestDoc {
  return {
    type: 'request',
    version: 1,
    method: 'GET',
    url: '',
    query: [],
    headers: [],
    extract: [],
    assert: [],
  }
}

function emptyFolderDoc(): FolderMetaDoc {
  return { type: 'folder', version: 1, variables: undefined, headers: [], order: [] } as unknown as FolderMetaDoc
}

// ---------- 自动保存（技术文档 6.1：停止输入后延迟保存；可在设置里关闭） ----------

const timers = new Map<string, ReturnType<typeof setTimeout>>()
let autosaveEnabled = true
let autosaveDelayMs = 1000

/** 设置界面保存后调用（LP2-21）。 */
export function configureAutosave(enabled: boolean, delayMs: number): void {
  autosaveEnabled = enabled
  autosaveDelayMs = Math.max(200, delayMs)
}

function scheduleAutosave(id: string) {
  if (!autosaveEnabled) return
  const existing = timers.get(id)
  if (existing) clearTimeout(existing)
  timers.set(
    id,
    setTimeout(() => {
      timers.delete(id)
      void useTabsStore.getState().save(id)
    }, autosaveDelayMs),
  )
}
