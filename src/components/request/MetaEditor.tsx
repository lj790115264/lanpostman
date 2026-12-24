import { useEffect, useState } from 'react'
import type {
  Auth,
  CollectionMetaDoc,
  FolderMetaDoc,
  KeyValueRow,
  MetaDoc,
} from '../../api/types'
import { useTabsStore, type MetaTab } from '../../stores/tabs'
import KeyValueTable from './KeyValueTable'
import { AuthPanel } from './panels'

type PanelKey = 'description' | 'variables' | 'headers' | 'auth' | 'scripts' | 'order'

/** 集合 / 文件夹元数据编辑器（LP3-05，技术文档 5.3、5.4）。 */
export default function MetaEditor(props: { tab: MetaTab }) {
  const { tab } = props
  const updateMeta = useTabsStore((s) => s.updateMeta)
  const save = useTabsStore((s) => s.save)
  const [panel, setPanel] = useState<PanelKey>(
    tab.metaKind === 'collection' ? 'variables' : 'description',
  )

  const onChange = (patch: Partial<MetaDoc>) => updateMeta(tab.id, patch)
  const isCollection = tab.metaKind === 'collection'
  const doc = tab.doc as CollectionMetaDoc | FolderMetaDoc

  const badge = (key: PanelKey) => {
    if (key === 'variables' && isCollection) {
      const n = Object.keys((doc as CollectionMetaDoc).variables ?? {}).length
      return n > 0 ? String(n) : null
    }
    if (key === 'headers' && doc.headers.some((r) => !r.disabled)) {
      return String(doc.headers.filter((r) => !r.disabled).length)
    }
    if (key === 'auth' && doc.auth && doc.auth.type !== 'inherit') return doc.auth.type
    if (key === 'scripts' && (doc.preRequest || doc.tests)) return '原文'
    return null
  }

  const panels: [PanelKey, string][] = [
    ...(isCollection ? ([['variables', '变量']] as [PanelKey, string][]) : []),
    ['description', '描述'],
    ['headers', '请求头'],
    ['auth', '认证'],
    ['scripts', '脚本原文'],
    ['order', '顺序'],
  ]

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex items-center gap-2 border-b border-neutral-200 px-3 py-1.5 text-xs">
        <span className="font-medium">{isCollection ? '集合设置' : '文件夹设置'}</span>
        <span className="text-neutral-400" title={tab.path}>
          {tab.title}
        </span>
        <button
          className="ml-auto rounded bg-blue-600 px-3 py-1 text-white hover:bg-blue-700 disabled:opacity-50"
          disabled={!tab.dirty}
          onClick={() => void save(tab.id)}
        >
          {tab.dirty ? '保存' : '已保存'}
        </button>
      </div>
      <div className="flex gap-1 border-b border-neutral-200 px-3 pt-2 text-xs">
        {panels.map(([key, label]) => {
          const mark = badge(key)
          return (
            <button
              key={key}
              className={`flex items-center gap-1 rounded-t px-2.5 py-1.5 ${
                panel === key
                  ? 'border-x border-t border-neutral-200 bg-white font-medium'
                  : 'text-neutral-500 hover:text-neutral-800'
              }`}
              onClick={() => setPanel(key)}
            >
              {label}
              {mark && <span className="rounded bg-neutral-200 px-1 text-[10px] text-neutral-600">{mark}</span>}
            </button>
          )
        })}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto bg-white">
        {panel === 'variables' && isCollection && (
          <VariablesTable
            variables={(doc as CollectionMetaDoc).variables ?? {}}
            onChange={(variables) => onChange({ variables } as Partial<MetaDoc>)}
          />
        )}
        {panel === 'description' && (
          <textarea
            className="h-64 w-full resize-y border-0 p-3 text-sm outline-none"
            placeholder={isCollection ? '集合描述' : '文件夹描述'}
            value={doc.description ?? ''}
            onChange={(e) => onChange({ description: e.target.value || undefined })}
          />
        )}
        {panel === 'headers' && (
          <KeyValueTable
            rows={doc.headers}
            onChange={(rows: KeyValueRow[]) => onChange({ headers: rows } as Partial<MetaDoc>)}
            keyPlaceholder="Header 名"
          />
        )}
        {panel === 'auth' && (
          <AuthPanel auth={doc.auth} onChange={(auth: Auth | undefined) => onChange({ auth } as Partial<MetaDoc>)} />
        )}
        {panel === 'scripts' && (
          <div className="p-3 text-xs">
            <div className="mb-2 rounded bg-amber-50 px-2 py-1 text-amber-700">
              v1 不执行集合 / 文件夹级脚本；这里只保存原文，导入的脚本在导入报告里逐项列出
              （技术文档 1.4）。
            </div>
            {doc.preRequest ? (
              <>
                <div className="mb-1 text-neutral-500">Pre-request 原文</div>
                <pre className="mb-3 max-h-48 overflow-auto rounded bg-neutral-50 p-2 font-mono text-[11px]">
                  {doc.preRequest}
                </pre>
              </>
            ) : null}
            {doc.tests ? (
              <>
                <div className="mb-1 text-neutral-500">Tests 原文</div>
                <pre className="max-h-48 overflow-auto rounded bg-neutral-50 p-2 font-mono text-[11px]">
                  {doc.tests}
                </pre>
              </>
            ) : null}
            {!doc.preRequest && !doc.tests && (
              <div className="text-neutral-400">（无脚本）</div>
            )}
          </div>
        )}
        {panel === 'order' && (
          <div className="p-3 text-xs">
            <div className="mb-2 text-neutral-400">
              拖动树里的项可以调整顺序；清单存在时显示如下（技术文档 5.4）。
            </div>
            {doc.order.length === 0 ? (
              <div className="text-neutral-400">没有自定义顺序（按名称自然排序）</div>
            ) : (
              <ol className="list-decimal pl-5 font-mono">
                {doc.order.map((name) => (
                  <li key={name}>{name}</li>
                ))}
              </ol>
            )}
          </div>
        )}
      </div>
    </div>
  )
}

/** 集合变量的键值编辑（键按字典序写回，技术文档 5.3）。 */
function VariablesTable(props: {
  variables: Record<string, string>
  onChange: (variables: Record<string, string>) => void
}) {
  const { variables, onChange } = props
  const [rows, setRows] = useState<[string, string][]>(() =>
    Object.entries(variables).sort(([a], [b]) => a.localeCompare(b)),
  )

  // 外部变量变化时同步（文件监听重载）
  useEffect(() => {
    setRows(Object.entries(variables).sort(([a], [b]) => a.localeCompare(b)))
  }, [variables])

  const commit = (next: [string, string][]) => {
    setRows(next)
    onChange(Object.fromEntries(next.filter(([k]) => k.trim() !== '')))
  }

  return (
    <div className="text-xs">
      <table className="w-full">
        <thead>
          <tr className="border-b border-neutral-200 text-left text-neutral-400">
            <th className="w-64 px-1.5 py-1 font-normal">变量名</th>
            <th className="px-1.5 py-1 font-normal">值</th>
            <th className="w-8" />
          </tr>
        </thead>
        <tbody>
          {rows.map(([k, v], i) => (
            <tr key={i} className="border-b border-neutral-100">
              <td className="py-0.5">
                <input
                  className="w-full rounded border border-transparent px-1.5 py-1 font-mono outline-none hover:border-neutral-200 focus:border-blue-400"
                  value={k}
                  onChange={(e) =>
                    commit(rows.map((r, idx) => (idx === i ? [e.target.value, r[1]] : r)))
                  }
                />
              </td>
              <td className="py-0.5">
                <input
                  className="w-full rounded border border-transparent px-1.5 py-1 font-mono outline-none hover:border-neutral-200 focus:border-blue-400"
                  value={v}
                  onChange={(e) =>
                    commit(rows.map((r, idx) => (idx === i ? [r[0], e.target.value] : r)))
                  }
                />
              </td>
              <td>
                <button
                  className="w-8 text-neutral-400 hover:text-red-600"
                  onClick={() => commit(rows.filter((_, idx) => idx !== i))}
                >
                  ×
                </button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <button
        className="px-1.5 py-1 text-[11px] text-blue-600 hover:bg-blue-50"
        onClick={() => commit([...rows, ['newVar', '']])}
      >
        + 添加变量
      </button>
    </div>
  )
}
