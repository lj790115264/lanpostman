import { useEffect, useState } from 'react'
import { listen, isTauri } from './api/client'
import * as api from './api/commands'
import type {
  AppReadyEvent,
  RunDoneEvent,
  RunStreamEvent,
  WorkspaceChangedEvent,
} from './api/types'
import EnvBar from './components/env/EnvBar'
import EnvManager from './components/env/EnvManager'
import HistoryPanel from './components/history/HistoryPanel'
import ImportDialog from './components/import/ImportDialog'
import Modal from './components/common/Modal'
import MetaEditor from './components/request/MetaEditor'
import { MethodUrlBar } from './components/request/panels'
import RequestEditor from './components/request/RequestEditor'
import TabBar from './components/request/TabBar'
import { ResponseArea } from './components/response/ResponseArea'
import SettingsDialog from './components/settings/SettingsDialog'
import CollectionTree from './components/tree/CollectionTree'
import { useRunStore } from './stores/run'
import { useTabsStore } from './stores/tabs'
import { useWorkspaceStore } from './stores/workspace'

type DialogKind = 'history' | 'import' | 'settings' | 'envManager' | 'saveAs' | null

export default function App() {
  const snapshot = useWorkspaceStore((s) => s.snapshot)
  const activeId = useTabsStore((s) => s.activeId)
  const activeTab = useTabsStore((s) =>
    s.activeId ? s.tabs.find((t) => t.id === s.activeId) : undefined,
  )
  const activeRun = useRunStore((s) => (activeId ? s.runs[activeId] : undefined))
  const [version, setVersion] = useState('')
  const [ready, setReady] = useState(false)
  const [dialog, setDialog] = useState<DialogKind>(null)

  // 后端就绪（LP0-05 的示例事件）
  useEffect(() => {
    const inTauri =
      typeof (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ !==
      'undefined'
    if (!inTauri) {
      setReady(true) // 浏览器开发模式下跳过
      setVersion('browser')
      return
    }
    import('@tauri-apps/api/core')
      .then(({ invoke }) => invoke<string>('app_version'))
      .then(setVersion)
      .catch(() => setVersion('?'))
    const un = listen<AppReadyEvent>('app://ready', () => setReady(true))
    return () => {
      void un.then((f) => f())
    }
  }, [])

  // 全局事件（技术文档 7.3）
  useEffect(() => {
    const unListens: Promise<() => void>[] = [
      listen<RunStreamEvent>('run://event', (e) => {
        if (e.kind === 'console') {
          useRunStore
            .getState()
            .onConsole(e.runId, { level: e.level, text: e.text, atMs: e.atMs })
        } else {
          useRunStore.getState().onProgress(e.runId, e.receivedBytes)
        }
      }),
      listen<RunDoneEvent>('run://done', (e) => {
        void useRunStore.getState().onDone(e.runId, e.result)
      }),
      // 文件监听（LP3-03）
      listen<WorkspaceChangedEvent>('workspace://changed', (e) => {
        useWorkspaceStore.getState().handleChanged(e.kind, e.paths)
      }),
    ]
    return () => {
      void Promise.all(unListens).then((fns) => fns.forEach((f) => f()))
    }
  }, [])

  // 界面状态持久化（LP3-10）：展开与标签页变化后防抖保存
  const expanded = useWorkspaceStore((s) => s.expanded)
  useEffect(() => {
    useWorkspaceStore.getState().persistUiSoon()
  }, [expanded, activeId])

  // 快捷键（技术文档 8.6）
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey
      if (mod && e.key.toLowerCase() === 's') {
        e.preventDefault()
        const id = useTabsStore.getState().activeId
        if (id) void useTabsStore.getState().save(id)
      }
      if (mod && e.key.toLowerCase() === 'w') {
        e.preventDefault()
        const id = useTabsStore.getState().activeId
        if (id) useTabsStore.getState().close(id)
      }
      if (mod && e.key === 'Enter') {
        e.preventDefault()
        void sendActive()
      }
      // Esc 取消进行中的发送（LP2-23）
      if (e.key === 'Escape') {
        const id = useTabsStore.getState().activeId
        const run = id ? useRunStore.getState().runs[id] : undefined
        if (run?.running && run.runId !== undefined) {
          useRunStore.getState().cancel(id!)
        }
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  const sendActive = async () => {
    const { activeId, tabs } = useTabsStore.getState()
    const tab = tabs.find((t) => t.id === activeId)
    if (!tab || tab.kind !== 'request') return
    const { root, selectedEnv } = useWorkspaceStore.getState()
    const run = useRunStore.getState().runs[tab.id]
    if (run?.running) {
      useRunStore.getState().cancel(tab.id)
      return
    }
    await useRunStore.getState().send(tab.id, {
      request: tab.doc,
      requestPath: tab.path,
      environment: selectedEnv ?? undefined,
      workspaceRoot: root ?? undefined,
    })
  }

  const topButton = 'rounded px-2 py-1 text-xs hover:bg-neutral-200'

  return (
    <div className="flex h-full flex-col">
      {/* 顶栏 */}
      <header className="flex items-center gap-3 border-b border-neutral-200 px-3 py-1.5 text-sm">
        <span className="font-semibold">lanpostman</span>
        {snapshot && (
          <span className="text-xs text-neutral-500">{snapshot.collections.length} 个集合</span>
        )}
        <div className="ml-auto flex items-center gap-1">
          <EnvBar />
          <span className="mx-1 h-4 w-px bg-neutral-200" />
          <button className={topButton} title="发送历史" onClick={() => setDialog('history')}>
            历史
          </button>
          <button
            className={topButton}
            title="导入 Postman 集合 / 环境 / cURL"
            onClick={() => setDialog('import')}
          >
            导入
          </button>
          <button className={topButton} title="管理环境" onClick={() => setDialog('envManager')}>
            环境
          </button>
          <button className={topButton} title="应用设置" onClick={() => setDialog('settings')}>
            设置
          </button>
        </div>
      </header>

      {/* 主体 */}
      <div className="flex min-h-0 flex-1">
        <aside className="flex w-64 shrink-0 flex-col border-r border-neutral-200 bg-neutral-50">
          <CollectionTree />
        </aside>
        <main className="flex min-h-0 min-w-0 flex-1 flex-col bg-neutral-100">
          <TabBar />
          {activeTab ? (
            activeTab.kind === 'request' ? (
              <div className="flex min-h-0 flex-1 flex-col">
                <MethodUrlBar
                  doc={activeTab.doc}
                  running={!!activeRun?.running}
                  onChange={(patch) => useTabsStore.getState().update(activeTab.id, patch)}
                  onSend={() => void sendActive()}
                  onCancel={() => useRunStore.getState().cancel(activeTab.id)}
                />
                {activeTab.error && (
                  <div className="border-b border-neutral-200 bg-red-50 px-3 py-1 text-xs text-red-600">
                    {activeTab.error}
                  </div>
                )}
                {activeTab.conflict && (
                  <ConflictBar tabId={activeTab.id} path={activeTab.path ?? ''} />
                )}
                {!activeTab.path && (
                  <SaveAsBar
                    tabId={activeTab.id}
                    onOpenSaveAs={() => setDialog('saveAs')}
                  />
                )}
                <RequestEditor tab={activeTab} />
                <ResponseArea tab={activeTab} />
              </div>
            ) : (
              <MetaEditor tab={activeTab} />
            )
          ) : (
            <div className="flex flex-1 flex-col items-center justify-center gap-3 text-sm text-neutral-400">
              {snapshot ? '从左侧打开一个请求，或点 + 新建' : '先在左侧打开一个工作区目录'}
              {snapshot === null &&
                (isTauri() ? (
                  <button
                    className="rounded bg-blue-600 px-4 py-1.5 text-white hover:bg-blue-700"
                    onClick={() => void useWorkspaceStore.getState().openWithDialog()}
                  >
                    打开工作区
                  </button>
                ) : (
                  <div className="rounded bg-amber-50 px-4 py-2 text-xs text-amber-700">
                    浏览器预览模式没有后端，请用桌面应用操作
                  </div>
                ))}
            </div>
          )}
        </main>
      </div>

      {/* 状态栏 */}
      <footer className="flex items-center gap-3 border-t border-neutral-200 px-3 py-1 text-xs text-neutral-500">
        <span>{activeTab ? activeTab.title : '未打开请求'}</span>
        <span className="ml-auto">
          v{version || '…'} · {ready ? '后端已就绪' : '连接中…'}
        </span>
      </footer>

      {/* 对话框 */}
      {dialog === 'history' && <HistoryPanel onClose={() => setDialog(null)} />}
      {dialog === 'import' && <ImportDialog onClose={() => setDialog(null)} />}
      {dialog === 'envManager' && <EnvManager onClose={() => setDialog(null)} />}
      {dialog === 'settings' && <SettingsDialog onClose={() => setDialog(null)} />}
      {dialog === 'saveAs' && activeTab && (
        <SaveAsDialog tabId={activeTab.id} onClose={() => setDialog(null)} />
      )}
    </div>
  )
}

/** 冲突提示条（LP3-04）：放弃修改 / 查看磁盘版本 / 覆盖保存。 */
function ConflictBar(props: { tabId: string; path: string }) {
  const { discardChanges, setConflict, save } = useTabsStore.getState()
  const [diskText, setDiskText] = useState<string | null>(null)
  return (
    <div className="border-b border-neutral-200 bg-amber-50 px-3 py-1 text-xs text-amber-700">
      <div className="flex items-center gap-2">
        磁盘上的文件已被外部修改，界面上的修改未保存。
        <button
          className="rounded px-2 py-0.5 hover:bg-amber-100"
          onClick={() => void discardChanges(props.tabId)}
        >
          放弃我的修改
        </button>
        <button
          className="rounded px-2 py-0.5 hover:bg-amber-100"
          onClick={() => {
            void api.readDocumentRaw(props.path).then((text) => setDiskText(text))
          }}
        >
          查看磁盘版本
        </button>
        <button
          className="rounded px-2 py-0.5 hover:bg-amber-100"
          onClick={() => {
            setConflict(props.tabId, false)
            void save(props.tabId)
          }}
        >
          仍要覆盖
        </button>
      </div>
      {diskText !== null && (
        <pre className="mt-1 max-h-64 overflow-auto rounded bg-white p-2 font-mono text-[11px]">
          {diskText}
        </pre>
      )}
    </div>
  )
}

/** 未落盘请求的提示条（历史恢复 / cURL 导入 / 新建）。 */
function SaveAsBar(props: { tabId: string; onOpenSaveAs: () => void }) {
  return (
    <div className="flex items-center gap-2 border-b border-neutral-200 bg-blue-50 px-3 py-1 text-xs text-blue-700">
      该请求未保存到集合。
      <button className="rounded px-2 py-0.5 hover:bg-blue-100" onClick={props.onOpenSaveAs}>
        保存到集合…
      </button>
    </div>
  )
}

/** 另存为：选择集合 + 命名（技术文档 6.1：恢复的请求位置为空，由用户决定）。 */
function SaveAsDialog(props: { tabId: string; onClose: () => void }) {
  const snapshot = useWorkspaceStore((s) => s.snapshot)
  const [dir, setDir] = useState(snapshot?.collections[0]?.path ?? '')
  const [name, setName] = useState('')
  const [error, setError] = useState<string | null>(null)

  return (
    <Modal title="保存到集合" width="w-[420px]" onClose={props.onClose}>
      <div className="space-y-3 text-xs">
        <label className="block">
          <span className="mb-1 block text-neutral-500">目标集合</span>
          <select
            className="w-full rounded border border-neutral-300 px-2 py-1.5"
            value={dir}
            onChange={(e) => setDir(e.target.value)}
          >
            {(snapshot?.collections ?? []).map((c) => (
              <option key={c.path} value={c.path}>
                {c.name}
              </option>
            ))}
          </select>
        </label>
        <label className="block">
          <span className="mb-1 block text-neutral-500">请求名称（同时是文件名）</span>
          <input
            className="w-full rounded border border-neutral-300 px-2 py-1.5 outline-none focus:border-blue-500"
            value={name}
            onChange={(e) => setName(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && name.trim() && dir) {
                void useTabsStore
                  .getState()
                  .saveAs(props.tabId, dir, name.trim())
                  .then(() => props.onClose())
                  .catch((err) => setError((err as Error).message))
              }
            }}
          />
        </label>
        {error && <div className="text-red-600">{error}</div>}
        <div className="flex justify-end">
          <button
            className="rounded bg-blue-600 px-4 py-1.5 text-white hover:bg-blue-700 disabled:opacity-50"
            disabled={!name.trim() || !dir}
            onClick={() => {
              void useTabsStore
                .getState()
                .saveAs(props.tabId, dir, name.trim())
                .then(() => props.onClose())
                .catch((err) => setError((err as Error).message))
            }}
          >
            保存
          </button>
        </div>
      </div>
    </Modal>
  )
}
