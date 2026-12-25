import { useState } from 'react'
import * as api from '../../api/commands'
import type { Auth, Body, KeyValueRow, RequestDoc, RawLanguage } from '../../api/types'
import KeyValueTable from './KeyValueTable'

const METHODS = ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS']

/** 方法与 URL 栏（LP2-11）+ 发送/取消（LP2-15）+ cURL 导出（LP5-07）。 */
export function MethodUrlBar(props: {
  doc: RequestDoc
  running: boolean
  onChange: (patch: Partial<RequestDoc>) => void
  onSend: () => void
  onCancel: () => void
}) {
  const { doc, running, onChange, onSend, onCancel } = props
  const [copied, setCopied] = useState(false)

  const exportCurl = async () => {
    try {
      const cmd = await api.exportCurl(doc)
      await navigator.clipboard.writeText(cmd)
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1500)
    } catch {
      // 导出失败静默（按钮反馈不会出现）
    }
  }

  return (
    <div className="flex items-center gap-2 border-b border-neutral-200 px-3 py-2">
      <select
        className="rounded border border-neutral-300 bg-white px-2 py-1.5 text-xs font-semibold outline-none focus:border-blue-500"
        value={METHODS.includes(doc.method) ? doc.method : doc.method}
        onChange={(e) => onChange({ method: e.target.value })}
      >
        {METHODS.includes(doc.method) ? null : <option value={doc.method}>{doc.method}</option>}
        {METHODS.map((m) => (
          <option key={m} value={m}>
            {m}
          </option>
        ))}
      </select>
      <input
        className="min-w-0 flex-1 rounded border border-neutral-300 px-3 py-1.5 font-mono text-xs outline-none focus:border-blue-500"
        placeholder="https://{{baseUrl}}/users"
        value={doc.url}
        onChange={(e) => onChange({ url: e.target.value })}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
            if (running) {
              onCancel()
            } else {
              onSend()
            }
          }
        }}
      />
      {running ? (
        <button
          className="rounded bg-red-600 px-4 py-1.5 text-xs font-medium text-white hover:bg-red-700"
          onClick={onCancel}
        >
          取消
        </button>
      ) : (
        <button
          className="rounded bg-green-600 px-4 py-1.5 text-xs font-medium text-white hover:bg-green-700"
          onClick={onSend}
        >
          发送
        </button>
      )}
      {/* LP5-07：导出 cURL（复制到剪贴板） */}
      {!running && (
        <button
          className="rounded border border-neutral-300 px-2 py-1.5 text-xs text-neutral-500 hover:bg-neutral-100"
          title={copied ? '已复制到剪贴板' : '导出为 cURL 命令（复制到剪贴板）'}
          onClick={() => void exportCurl()}
        >
          {copied ? '已复制' : '</>'}
        </button>
      )}
    </div>
  )
}

const RAW_LANGUAGES: RawLanguage[] = ['json', 'xml', 'text', 'html', 'javascript']

/** 请求体面板（LP2-14）。 */
export function BodyPanel(props: {
  body?: Body
  requestDir?: string
  onChange: (body: Body | undefined) => void
}) {
  const { body, requestDir, onChange } = props
  const mode = body?.mode ?? 'none'

  const setMode = (mode: Body['mode']) => {
    if (mode === 'none') {
      onChange(undefined)
      return
    }
    if (mode === 'raw') {
      onChange({ mode, raw: body?.raw ?? { language: 'json', text: '' } })
      return
    }
    if (mode === 'urlencoded') {
      onChange({ mode, urlencoded: body?.urlencoded ?? [] })
      return
    }
    onChange({ mode, formData: body?.formData ?? [] })
  }

  return (
    <div className="p-2">
      <div className="mb-2 flex gap-1 text-xs">
        {(['none', 'raw', 'urlencoded', 'form-data'] as Body['mode'][]).map((m) => (
          <button
            key={m}
            className={`rounded px-2 py-1 ${mode === m ? 'bg-blue-600 text-white' : 'hover:bg-neutral-200'}`}
            onClick={() => setMode(m)}
          >
            {m}
          </button>
        ))}
      </div>
      {mode === 'raw' && body?.raw && (
        <div>
          <select
            className="mb-2 rounded border border-neutral-300 px-2 py-1 text-xs"
            value={body.raw.language}
            onChange={(e) =>
              onChange({
                ...body,
                raw: { ...body.raw!, language: e.target.value as RawLanguage },
              })
            }
          >
            {RAW_LANGUAGES.map((l) => (
              <option key={l} value={l}>
                {l}
              </option>
            ))}
          </select>
          <textarea
            className="h-64 w-full resize-y rounded border border-neutral-300 bg-white p-2 font-mono text-xs outline-none focus:border-blue-500"
            placeholder='{"name": "tom"}'
            value={body.raw.text}
            onChange={(e) => onChange({ ...body, raw: { ...body.raw!, text: e.target.value } })}
            spellCheck={false}
          />
        </div>
      )}
      {mode === 'urlencoded' && (
        <KeyValueTable
          rows={body?.urlencoded ?? []}
          onChange={(rows: KeyValueRow[]) => onChange({ ...body!, urlencoded: rows })}
        />
      )}
      {mode === 'form-data' && (
        <FormDataTable
          rows={body?.formData ?? []}
          requestDir={requestDir}
          onChange={(rows) => onChange({ ...body!, formData: rows })}
        />
      )}
    </div>
  )
}

/** form-data 的文本行与文件行（LP2-14）。 */
function FormDataTable(props: {
  rows: NonNullable<Body['formData']>
  requestDir?: string
  onChange: (rows: NonNullable<Body['formData']>) => void
}) {
  const { rows, requestDir, onChange } = props

  const update = (index: number, patch: Partial<NonNullable<Body['formData']>[number]>) => {
    onChange(rows.map((r, i) => (i === index ? { ...r, ...patch } : r)))
  }

  const pickFile = async (index: number) => {
    const { open } = await import('@tauri-apps/plugin-dialog')
    const picked = await open({ title: '选择文件' })
    if (typeof picked === 'string') {
      update(index, { type: 'file', src: toRelativeOrAbsolute(picked, requestDir), value: undefined })
    }
  }

  return (
    <div className="text-xs">
      <div className="flex items-center gap-2 border-b border-neutral-200 px-1.5 py-1 text-[11px] text-neutral-400">
        <span className="w-6">启用</span>
        <span className="w-24">类型</span>
        <span className="flex-1">键</span>
        <span className="flex-1">值 / 文件</span>
        <span className="w-6" />
      </div>
      {rows.map((row, i) => (
        <div key={i} className="flex items-center gap-2 border-b border-neutral-100 px-1.5">
          <input
            type="checkbox"
            className="w-6 accent-blue-600"
            checked={!row.disabled}
            onChange={(e) => update(i, { disabled: !e.target.checked })}
          />
          <select
            className="w-24 rounded border border-neutral-200 px-1 py-1"
            value={row.type}
            onChange={(e) =>
              update(i, {
                type: e.target.value as 'text' | 'file',
                ...(e.target.value === 'file'
                  ? { src: row.src ?? '', value: undefined }
                  : { value: row.value ?? '', src: undefined }),
              })
            }
          >
            <option value="text">text</option>
            <option value="file">file</option>
          </select>
          <input
            className="min-w-0 flex-1 rounded border border-transparent px-1.5 py-1 font-mono outline-none hover:border-neutral-200 focus:border-blue-400"
            placeholder="键"
            value={row.key}
            onChange={(e) => update(i, { key: e.target.value })}
          />
          {row.type === 'text' ? (
            <input
              className="min-w-0 flex-1 rounded border border-transparent px-1.5 py-1 font-mono outline-none hover:border-neutral-200 focus:border-blue-400"
              placeholder="值"
              value={row.value ?? ''}
              onChange={(e) => update(i, { value: e.target.value })}
            />
          ) : (
            <div className="flex min-w-0 flex-1 items-center gap-1">
              <input
                className="min-w-0 flex-1 rounded border border-transparent px-1.5 py-1 font-mono outline-none hover:border-neutral-200 focus:border-blue-400"
                placeholder="文件路径（相对请求文件目录）"
                value={row.src ?? ''}
                onChange={(e) => update(i, { src: e.target.value })}
              />
              <button
                className="shrink-0 rounded border border-neutral-300 px-1.5 py-1 hover:bg-neutral-100"
                onClick={() => void pickFile(i)}
              >
                选择文件
              </button>
            </div>
          )}
          <button
            className="w-6 rounded text-neutral-400 hover:bg-red-50 hover:text-red-600"
            onClick={() => onChange(rows.filter((_, idx) => idx !== i))}
          >
            ×
          </button>
        </div>
      ))}
      <button
        className="px-1.5 py-1 text-[11px] text-blue-600 hover:bg-blue-50"
        onClick={() => onChange([...rows, { key: '', type: 'text', value: '' }])}
      >
        + 添加
      </button>
    </div>
  )
}

function toRelativeOrAbsolute(abs: string, requestDir?: string): string {
  if (!requestDir) return abs
  const norm = (p: string) => p.replace(/[\\/]+/g, '/').replace(/\/$/, '')
  const a = norm(abs)
  const d = norm(requestDir)
  if (a.toLowerCase().startsWith(d.toLowerCase() + '/')) {
    return a.slice(d.length + 1)
  }
  return abs
}

const AUTH_TYPES: Auth['type'][] = ['inherit', 'none', 'basic', 'bearer', 'apikey']

/** 认证面板（LP2-13，技术文档 5.2 的 auth 写法）。 */
export function AuthPanel(props: {
  auth?: Auth
  /** 继承呈现（LP3-06）：上级解析后的有效认证。 */
  effective?: import('../../api/types').EffectiveAuthView | null
  onChange: (auth: Auth | undefined) => void
}) {
  const { auth, onChange } = props
  const type = auth?.type ?? 'inherit'

  const setType = (t: Auth['type']) => {
    if (t === 'inherit') {
      onChange(undefined)
      return
    }
    const base: Auth = { type: t }
    if (t === 'basic') base.basic = { username: '', password: '' }
    if (t === 'bearer') base.bearer = { token: '' }
    if (t === 'apikey') base.apikey = { key: '', value: '', in: 'header' }
    onChange(base)
  }

  const inputCls =
    'rounded border border-neutral-300 px-2 py-1 font-mono text-xs outline-none focus:border-blue-500'

  return (
    <div className="space-y-2 p-2 text-xs">
      <div className="flex gap-1">
        {AUTH_TYPES.map((t) => (
          <button
            key={t}
            className={`rounded px-2 py-1 ${type === t ? 'bg-blue-600 text-white' : 'hover:bg-neutral-200'}`}
            onClick={() => setType(t)}
          >
            {t}
          </button>
        ))}
      </div>
      {type === 'inherit' && (
        <div className="space-y-1 text-neutral-400">
          <div>继承上级（集合/文件夹）的认证。</div>
          {/* LP3-06：显示解析后的继承结果 */}
          {props.effective && (
            <div className="rounded bg-neutral-50 p-2">
              当前生效：
              <span className="font-mono text-neutral-700">
                {props.effective.auth.type === 'none'
                  ? '无认证'
                  : props.effective.auth.type === 'basic'
                    ? props.effective.auth.basic
                      ? `basic（${props.effective.auth.basic.username} / ******）`
                      : 'basic'
                    : props.effective.auth.type === 'bearer'
                      ? props.effective.auth.bearer
                        ? `bearer（${props.effective.auth.bearer.token || '{{token}}'}）`
                        : 'bearer'
                      : props.effective.auth.type === 'apikey'
                        ? props.effective.auth.apikey
                          ? `apikey（${props.effective.auth.apikey.key} → ${props.effective.auth.apikey.in}）`
                          : 'apikey'
                        : 'inherit'}
              </span>
              <div className="mt-1 text-[11px]">在左侧树的“⚙ 集合/文件夹设置”里修改上级认证。</div>
            </div>
          )}
        </div>
      )}
      {type === 'basic' && auth?.basic && (
        <div className="flex items-center gap-2">
          <span className="w-16 text-neutral-500">用户名</span>
          <input className={inputCls} value={auth.basic.username} onChange={(e) => onChange({ ...auth, basic: { ...auth.basic!, username: e.target.value } })} />
          <span className="w-16 text-neutral-500">密码</span>
          <input className={inputCls} type="password" value={auth.basic.password} onChange={(e) => onChange({ ...auth, basic: { ...auth.basic!, password: e.target.value } })} />
        </div>
      )}
      {type === 'bearer' && auth?.bearer && (
        <div className="flex items-center gap-2">
          <span className="w-16 text-neutral-500">Token</span>
          <input className={`${inputCls} flex-1`} value={auth.bearer.token} onChange={(e) => onChange({ ...auth, bearer: { token: e.target.value } })} />
        </div>
      )}
      {type === 'apikey' && auth?.apikey && (
        <div className="flex flex-wrap items-center gap-2">
          <span className="w-16 text-neutral-500">键名</span>
          <input className={inputCls} value={auth.apikey.key} onChange={(e) => onChange({ ...auth, apikey: { ...auth.apikey!, key: e.target.value } })} />
          <span className="w-16 text-neutral-500">值</span>
          <input className={`${inputCls} flex-1`} value={auth.apikey.value} onChange={(e) => onChange({ ...auth, apikey: { ...auth.apikey!, value: e.target.value } })} />
          <span className="w-16 text-neutral-500">位置</span>
          <select
            className="rounded border border-neutral-300 px-2 py-1 text-xs"
            value={auth.apikey.in}
            onChange={(e) => onChange({ ...auth, apikey: { ...auth.apikey!, in: e.target.value as 'header' | 'query' } })}
          >
            <option value="header">header</option>
            <option value="query">query</option>
          </select>
        </div>
      )}
    </div>
  )
}
