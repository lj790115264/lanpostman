import { create } from 'zustand'
import * as api from '../api/commands'
import type { IpcError, WorkspaceSnapshot } from '../api/types'
import { useTabsStore } from './tabs'

interface WorkspaceStore {
  root: string | null
  snapshot: WorkspaceSnapshot | null
  selectedEnv: string | null
  recent: string[]
  /** 展开的目录路径集合。 */
  expanded: Set<string>
  loading: boolean
  error: IpcError | null

  openByPath: (path: string) => Promise<void>
  openWithDialog: () => Promise<void>
  rescan: () => Promise<void>
  refreshRecent: () => Promise<void>
  selectEnv: (name: string | null) => Promise<void>
  toggleExpand: (path: string) => void
  refreshEnvList: () => Promise<void>
  /** 文件监听事件处理（LP3-03）：结构变化重扫，内容变化交给标签页。 */
  handleChanged: (kind: 'structure' | 'content', paths: string[]) => void
  /** 界面状态防抖持久化（LP3-10）。 */
  persistUiSoon: () => void
}

export const useWorkspaceStore = create<WorkspaceStore>()((set, get) => ({
  root: null,
  snapshot: null,
  selectedEnv: null,
  recent: [],
  expanded: new Set(),
  loading: false,
  error: null,

  openByPath: async (path) => {
    set({ loading: true, error: null })
    try {
      const snapshot = await api.openWorkspace(path)
      const recent = await api.listRecentWorkspaces()
      set({
        root: snapshot.root,
        snapshot,
        recent,
        selectedEnv: null,
        expanded: new Set(snapshot.collections.map((c) => c.path)),
        loading: false,
      })
      // 恢复界面状态（LP3-10）：选中环境、展开、打开的标签页
      try {
        const ui = await api.loadWorkspaceUi(snapshot.root)
        const tabs = useTabsStore.getState()
        if (ui.selectedEnvironment) {
          await get().selectEnv(ui.selectedEnvironment)
        }
        set({ expanded: new Set(ui.expandedPaths) })
        for (const p of ui.openTabPaths) {
          await tabs.openByPath(p)
        }
      } catch {
        // 界面状态恢复失败不阻断打开
      }
    } catch (e) {
      set({ loading: false, error: e as IpcError })
    }
  },

  openWithDialog: async () => {
    const { open } = await import('@tauri-apps/plugin-dialog')
    const picked = await open({ directory: true, title: '选择工作区目录' })
    if (typeof picked === 'string') {
      await get().openByPath(picked)
    }
  },

  rescan: async () => {
    const { root } = get()
    if (!root) return
    try {
      const snapshot = await api.rescanWorkspace()
      // 展开状态里已经不存在的路径清理掉
      const valid = new Set<string>()
      const walk = (nodes: { path: string; children?: { path: string }[] }[]) => {
        for (const n of nodes) {
          valid.add(n.path)
          if ('children' in n) walk(n.children ?? [])
        }
      }
      walk(snapshot.collections)
      const expanded = new Set([...get().expanded].filter((p) => valid.has(p)))
      set({ snapshot, expanded })
    } catch (e) {
      set({ error: e as IpcError })
    }
  },

  refreshRecent: async () => {
    set({ recent: await api.listRecentWorkspaces() })
  },

  selectEnv: async (name) => {
    await api.selectEnvironment(name)
    set({ selectedEnv: name })
  },

  toggleExpand: (path) => {
    const expanded = new Set(get().expanded)
    if (expanded.has(path)) {
      expanded.delete(path)
    } else {
      expanded.add(path)
    }
    set({ expanded })
  },

  refreshEnvList: async () => {
    const snapshot = get().snapshot
    if (!snapshot) return
    // 环境文件操作后重新扫描（轻量，只重读环境目录）
    await get().rescan()
  },

  // ---------- LP3-03 文件监听 ----------

  handleChanged: (kind, paths) => {
    if (kind === 'structure') {
      void get().rescan()
    }
    // 内容变化交给标签页（脏 → 冲突；干净 → 重载）
    useTabsStore.getState().handleExternalChange(paths)
  },

  // ---------- LP3-10 界面状态持久化 ----------

  persistUiSoon: () => {
    const root = get().root
    if (!root) return
    if (uiTimer) clearTimeout(uiTimer)
    uiTimer = setTimeout(() => {
      uiTimer = undefined
      const { selectedEnv, expanded } = get()
      const openTabPaths = useTabsStore
        .getState()
        .tabs.filter((t) => t.path)
        .map((t) => t.path!)
      void api.saveWorkspaceUi(root, {
        selectedEnvironment: selectedEnv,
        expandedPaths: [...expanded],
        openTabPaths,
      })
    }, 1500)
  },
}))

let uiTimer: ReturnType<typeof setTimeout> | undefined
