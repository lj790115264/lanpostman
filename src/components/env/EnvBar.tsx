import { useEffect, useState } from 'react'
import * as api from '../../api/commands'
import { useEnvStore } from '../../stores/env'
import { useTabsStore } from '../../stores/tabs'
import { useWorkspaceStore } from '../../stores/workspace'

/** 顶栏的环境切换与变量查看（LP2-09 环境栏）。 */
export default function EnvBar() {
  const { snapshot, selectedEnv, selectEnv } = useWorkspaceStore()
  const { variables, refresh } = useEnvStore()
  const active = useTabsStore((s) => s.active())
  const [showVars, setShowVars] = useState(false)

  useEffect(() => {
    void refresh(active?.path)
    // 请求切换时带上集合上下文刷新有效变量
  }, [active?.path, refresh])

  const sortedVars = Object.entries(variables).sort(([a], [b]) => a.localeCompare(b))
  const sourceLabel: Record<string, string> = {
    overlay: '运行时',
    environment: '环境',
    collection: '集合',
    global: '全局',
  }

  return (
    <div className="relative">
      <div className="flex items-center gap-2">
        <span className="text-xs text-neutral-500">环境</span>
        <select
          className="rounded border border-neutral-300 px-2 py-1 text-xs outline-none focus:border-blue-500"
          value={selectedEnv ?? ''}
          onChange={(e) => {
            const name = e.target.value || null
            void selectEnv(name).then(() => refresh(active?.path))
          }}
        >
          <option value="">未选择</option>
          {snapshot?.environments.map((e) => (
            <option key={e.name} value={e.name}>
              {e.name}
            </option>
          ))}
        </select>
        <button
          className="rounded px-2 py-1 text-xs hover:bg-neutral-200"
          onClick={() => setShowVars((v) => !v)}
          title="查看有效变量"
        >
          变量
        </button>
        <button
          className="rounded px-2 py-1 text-xs hover:bg-neutral-200"
          title="清空运行时覆盖层"
          onClick={() => {
            void api.clearOverlay().then(() => refresh(active?.path))
          }}
        >
          清覆盖层
        </button>
      </div>
      {showVars && (
        <div className="absolute right-0 top-full z-40 mt-1 max-h-96 w-80 overflow-y-auto rounded border border-neutral-200 bg-white p-2 shadow-lg">
          <div className="mb-1 text-xs text-neutral-400">
            {'有效变量（覆盖层 > 环境 > 集合 > 全局）'}
          </div>
          {sortedVars.length === 0 && <div className="text-xs text-neutral-400">暂无变量</div>}
          <ul className="space-y-1">
            {sortedVars.map(([key, entry]) => (
              <li key={key} className="flex items-center gap-2 text-xs">
                <span
                  className={`rounded px-1 text-[10px] ${
                    entry.source === 'overlay'
                      ? 'bg-amber-100 text-amber-700'
                      : 'bg-neutral-100 text-neutral-500'
                  }`}
                  title={sourceLabel[entry.source]}
                >
                  {sourceLabel[entry.source]}
                </span>
                <span className="w-28 shrink-0 truncate font-mono" title={key}>
                  {key}
                </span>
                <span className="truncate font-mono text-neutral-600" title={entry.value}>
                  {entry.value}
                </span>
                {entry.source === 'overlay' && (
                  <button
                    className="ml-auto shrink-0 rounded px-1 text-[10px] text-blue-600 hover:bg-blue-50"
                    title="把覆盖层的值写入对应文件"
                    onClick={() => {
                      void api
                        .persistOverlay('environment')
                        .catch(() => undefined)
                        .then(() => refresh(active?.path))
                    }}
                  >
                    写入
                  </button>
                )}
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  )
}
