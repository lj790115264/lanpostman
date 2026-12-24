import { useEffect, useState } from 'react'
import * as api from '../../api/commands'
import type { HistoryEntry } from '../../api/types'
import Modal from '../common/Modal'
import { useTabsStore } from '../../stores/tabs'

/** 历史面板（LP2-19）：列表、恢复、删除、清空。 */
export default function HistoryPanel(props: { onClose: () => void }) {
  const [entries, setEntries] = useState<HistoryEntry[]>([])
  const [loading, setLoading] = useState(true)

  const load = async () => {
    setLoading(true)
    try {
      setEntries(await api.listHistory(100, 0))
    } catch {
      // 未打开工作区时列表为空
      setEntries([])
    }
    setLoading(false)
  }

  useEffect(() => {
    void load()
  }, [])

  const restore = (entry: HistoryEntry) => {
    const title =
      entry.requestPath?.split(/[\\/]/).pop()?.replace(/\.yaml$/, '') ??
      entry.url.split(/[\\/]/).pop() ??
      '历史请求'
    useTabsStore.getState().openFromDoc(entry.request, title)
    props.onClose()
  }

  const statusCls = (status: number) =>
    status < 300 ? 'bg-green-100 text-green-700' : status < 400 ? 'bg-blue-100 text-blue-700' : status < 500 ? 'bg-amber-100 text-amber-700' : 'bg-red-100 text-red-700'

  return (
    <Modal title="发送历史" width="w-[720px]" onClose={props.onClose}>
      <div className="mb-2 flex items-center text-xs text-neutral-400">
        按时间倒序，最多显示 100 条；恢复的请求不落在集合里，需“另存为”。
        <button
          className="ml-auto rounded px-2 py-0.5 text-red-600 hover:bg-red-50"
          onClick={async () => {
            await api.clearHistory()
            await load()
          }}
        >
          清空历史
        </button>
      </div>
      {loading && <div className="py-6 text-center text-xs text-neutral-400">加载中…</div>}
      {!loading && entries.length === 0 && (
        <div className="py-6 text-center text-xs text-neutral-400">还没有历史记录</div>
      )}
      <ul className="space-y-1">
        {entries.map((e) => (
          <li
            key={e.id}
            className="flex items-center gap-2 rounded border border-neutral-100 px-2 py-1.5 text-xs hover:bg-neutral-50"
          >
            <span className="w-14 shrink-0 font-semibold">{e.method}</span>
            <span className="min-w-0 flex-1 truncate font-mono" title={e.url}>
              {e.url}
            </span>
            {e.response && (
              <span className={`shrink-0 rounded px-1.5 py-0.5 ${statusCls(e.response.status)}`}>
                {e.response.status}
              </span>
            )}
            {e.response && <span className="shrink-0 text-neutral-400">{e.response.totalMs} ms</span>}
            {e.environment && <span className="shrink-0 text-neutral-400">[{e.environment}]</span>}
            <span className="shrink-0 text-neutral-400">{e.time.replace('T', ' ').slice(0, 19)}</span>
            <button
              className="shrink-0 rounded px-1.5 py-0.5 text-blue-600 hover:bg-blue-50"
              onClick={() => restore(e)}
            >
              恢复
            </button>
            <button
              className="shrink-0 rounded px-1.5 py-0.5 text-neutral-400 hover:bg-red-50 hover:text-red-600"
              onClick={async () => {
                await api.deleteHistory([e.id])
                await load()
              }}
            >
              删除
            </button>
          </li>
        ))}
      </ul>
    </Modal>
  )
}
