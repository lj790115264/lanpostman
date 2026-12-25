import { useTabsStore } from '../../stores/tabs'

/** 标签页条（LP2-10）。 */
export default function TabBar() {
  const { tabs, activeId, setActive, close, openNew } = useTabsStore()

  return (
    <div className="flex items-center gap-0.5 border-b border-neutral-200 bg-neutral-50 px-1.5">
      <div className="flex min-w-0 flex-1 items-end gap-0.5 overflow-x-auto">
        {tabs.map((t) => (
          <div
            key={t.id}
            className={`group flex cursor-pointer items-center gap-1.5 rounded-t border-x border-t px-3 py-1.5 text-xs ${
              t.id === activeId
                ? 'border-neutral-200 bg-white font-medium'
                : 'border-transparent text-neutral-500 hover:text-neutral-800'
            }`}
            onClick={() => setActive(t.id)}
            title={t.path ?? t.title}
          >
            <span className="max-w-48 truncate">{t.title}</span>
            {t.dirty && <span className="text-blue-500" title="未保存">●</span>}
            {t.conflict && <span className="text-amber-500" title="文件已被外部修改">⚠</span>}
            {/* LP5-05：未执行脚本的角标（集合/请求上的 Tests 保留原文） */}
            {t.kind === 'request' && t.doc.tests?.trim() && (
              <span className="text-amber-500" title="有 Tests 脚本未执行">
                T
              </span>
            )}
            {t.kind === 'request' && t.error && (
              <span className="text-red-500" title={t.error}>
                !
              </span>
            )}
            <button
              className="rounded px-0.5 text-neutral-400 opacity-0 hover:bg-neutral-200 group-hover:opacity-100"
              title="关闭"
              onClick={(e) => {
                e.stopPropagation()
                close(t.id)
              }}
            >
              ×
            </button>
          </div>
        ))}
      </div>
      <button
        className="shrink-0 rounded px-2 py-1 text-xs text-neutral-500 hover:bg-neutral-200"
        title="新建请求"
        onClick={openNew}
      >
        +
      </button>
    </div>
  )
}
