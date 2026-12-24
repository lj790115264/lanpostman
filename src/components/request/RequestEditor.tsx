import { useEffect, useState } from 'react'
import ReactMarkdown from 'react-markdown'
import remarkGfm from 'remark-gfm'
import * as api from '../../api/commands'
import type { EffectiveAuthView, RequestDoc } from '../../api/types'
import { useTabsStore, type RequestTab } from '../../stores/tabs'
import KeyValueTable from './KeyValueTable'
import { AuthPanel, BodyPanel } from './panels'

type PanelKey = 'params' | 'headers' | 'body' | 'auth' | 'settings' | 'description'

const PANELS: { key: PanelKey; label: string }[] = [
  { key: 'params', label: '参数' },
  { key: 'headers', label: '请求头' },
  { key: 'body', label: '请求体' },
  { key: 'auth', label: '认证' },
  { key: 'settings', label: '设置' },
  { key: 'description', label: '描述' },
]

/** 请求编辑器（LP2-11~14、LP2-24；继承呈现 LP3-06；描述预览 LP3-07）。 */
export default function RequestEditor(props: { tab: RequestTab }) {
  const { tab } = props
  const update = useTabsStore((s) => s.update)
  const [panel, setPanel] = useState<PanelKey>('params')
  const [effective, setEffective] = useState<EffectiveAuthView | null>(null)
  const [preview, setPreview] = useState(false)

  // 继承呈现（LP3-06）：认证 / 请求头面板打开时查询有效值
  useEffect(() => {
    if ((panel === 'auth' || panel === 'headers') && tab.path) {
      api
        .getEffectiveAuth(tab.path)
        .then(setEffective)
        .catch(() => setEffective(null))
    }
  }, [panel, tab.path])

  const onChange = (patch: Partial<RequestDoc>) => update(tab.id, patch)

  const badge = (key: PanelKey, doc: RequestDoc) => {
    if (key === 'params' && doc.query.some((r) => !r.disabled)) return String(doc.query.filter((r) => !r.disabled).length)
    if (key === 'headers' && doc.headers.some((r) => !r.disabled)) return String(doc.headers.filter((r) => !r.disabled).length)
    if (key === 'body' && doc.body && doc.body.mode !== 'none') return doc.body.mode
    if (key === 'auth' && doc.auth && doc.auth.type !== 'inherit') return doc.auth.type
    if (key === 'settings' && doc.settings) return '覆盖'
    return null
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex gap-1 border-b border-neutral-200 px-3 pt-2 text-xs">
        {PANELS.map((p) => {
          const mark = badge(p.key, tab.doc)
          return (
            <button
              key={p.key}
              className={`flex items-center gap-1 rounded-t px-2.5 py-1.5 ${
                panel === p.key
                  ? 'border-x border-t border-neutral-200 bg-white font-medium'
                  : 'text-neutral-500 hover:text-neutral-800'
              }`}
              onClick={() => setPanel(p.key)}
            >
              {p.label}
              {mark && <span className="rounded bg-neutral-200 px-1 text-[10px] text-neutral-600">{mark}</span>}
            </button>
          )
        })}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto bg-white">
        {panel === 'params' && (
          <KeyValueTable
            rows={tab.doc.query}
            onChange={(rows) => onChange({ query: rows })}
            keyPlaceholder="参数名"
          />
        )}
        {panel === 'headers' && (
          <div>
            <KeyValueTable
              rows={tab.doc.headers}
              onChange={(rows) => onChange({ headers: rows })}
              keyPlaceholder="Header 名"
            />
            {/* LP3-06：继承与注入后的有效请求头（只读） */}
            {effective && effective.headers.length > 0 && (
              <div className="border-t border-neutral-100 p-2">
                <div className="mb-1 text-[11px] text-neutral-400">
                  有效请求头（集合/文件夹继承 + 认证注入后；凭据未做变量替换）
                </div>
                <table className="w-full">
                  <tbody>
                    {effective.headers.map(([k, v], i) => (
                      <tr key={i} className="border-b border-neutral-100">
                        <td className="w-64 px-1.5 py-0.5 font-mono text-neutral-600">{k}</td>
                        <td className="px-1.5 py-0.5 font-mono">{v}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        )}
        {panel === 'body' && (
          <BodyPanel
            body={tab.doc.body}
            requestDir={tab.path ? tab.path.split(/[\\/]/).slice(0, -1).join('/') : undefined}
            onChange={(body) => onChange({ body })}
          />
        )}
        {panel === 'auth' && (
          <AuthPanel auth={tab.doc.auth} effective={effective} onChange={(auth) => onChange({ auth })} />
        )}
        {panel === 'settings' && (
          <SettingsPanel settings={tab.doc.settings} onChange={(settings) => onChange({ settings })} />
        )}
        {panel === 'description' && (
          <div>
            <div className="flex gap-1 px-3 pt-2 text-xs">
              <button
                className={`rounded px-2 py-1 ${preview ? 'bg-neutral-200' : 'bg-blue-600 text-white'}`}
                onClick={() => setPreview(false)}
              >
                编辑
              </button>
              <button
                className={`rounded px-2 py-1 ${preview ? 'bg-blue-600 text-white' : 'bg-neutral-200'}`}
                onClick={() => setPreview(true)}
              >
                预览
              </button>
            </div>
            {preview ? (
              <div className="prose-sm min-h-64 p-3 text-sm [&_a]:text-blue-600 [&_code]:rounded [&_code]:bg-neutral-100 [&_code]:px-1 [&_h1]:text-lg [&_h1]:font-bold [&_h2]:text-base [&_h2]:font-bold [&_li]:ml-4 [&_li]:list-disc [&_pre]:rounded [&_pre]:bg-neutral-50 [&_pre]:p-2 [&_table]:w-full">
                {/* react-markdown 默认不渲染原始 HTML（LP3-07 安全要求） */}
                <ReactMarkdown remarkPlugins={[remarkGfm]}>
                  {tab.doc.description ?? ''}
                </ReactMarkdown>
              </div>
            ) : (
              <textarea
                className="h-64 w-full resize-y border-0 p-3 text-sm outline-none"
                placeholder="请求描述（Markdown，随文件保存）"
                value={tab.doc.description ?? ''}
                onChange={(e) => onChange({ description: e.target.value || undefined })}
              />
            )}
          </div>
        )}
      </div>
    </div>
  )
}

/** 请求级设置覆盖（LP2-24，技术文档 6.4）。 */
function SettingsPanel(props: {
  settings?: RequestDoc['settings']
  onChange: (settings: RequestDoc['settings']) => void
}) {
  const { settings, onChange } = props
  const s = settings ?? {}

  return (
    <div className="space-y-2 p-3 text-xs">
      <label className="flex items-center gap-2">
        <span className="w-44 text-neutral-500">超时（毫秒，留空继承全局）</span>
        <input
          type="number"
          min={0}
          className="w-32 rounded border border-neutral-300 px-2 py-1 font-mono outline-none focus:border-blue-500"
          value={s.timeout ?? ''}
          onChange={(e) =>
            onChange({ ...s, timeout: e.target.value === '' ? undefined : Number(e.target.value) })
          }
        />
      </label>
      <label className="flex items-center gap-2">
        <span className="w-44 text-neutral-500">跟随重定向</span>
        <select
          className="rounded border border-neutral-300 px-2 py-1"
          value={s.followRedirects === undefined ? '' : s.followRedirects ? 'yes' : 'no'}
          onChange={(e) =>
            onChange({
              ...s,
              followRedirects: e.target.value === '' ? undefined : e.target.value === 'yes',
            })
          }
        >
          <option value="">继承全局</option>
          <option value="yes">是</option>
          <option value="no">否</option>
        </select>
      </label>
      <label className="flex items-center gap-2">
        <span className="w-44 text-neutral-500">SSL 证书校验</span>
        <select
          className="rounded border border-neutral-300 px-2 py-1"
          value={s.sslVerify === undefined ? '' : s.sslVerify ? 'yes' : 'no'}
          onChange={(e) =>
            onChange({ ...s, sslVerify: e.target.value === '' ? undefined : e.target.value === 'yes' })
          }
        >
          <option value="">继承全局</option>
          <option value="yes">是</option>
          <option value="no">否</option>
        </select>
      </label>
      <p className="text-[11px] text-neutral-400">
        未覆盖的项继承全局设置；全部为继承时不写 settings 字段。
      </p>
    </div>
  )
}
