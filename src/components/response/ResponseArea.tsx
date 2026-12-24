import { useMemo, useState } from 'react'
import * as api from '../../api/commands'
import { useRunStore } from '../../stores/run'
import type { RequestTab } from '../../stores/tabs'

/** 发送状态行 + 响应视图（LP2-15~17）。 */
export function ResponseArea(props: { tab: RequestTab }) {
  const { tab } = props
  const run = useRunStore((s) => s.runs[tab.id])
  const cancel = useRunStore((s) => s.cancel)
  const [subPanel, setSubPanel] = useState<'body' | 'headers' | 'actual' | 'redirects'>('body')

  if (!run || (!run.running && !run.result)) {
    return (
      <div className="flex min-h-32 items-center justify-center border-t border-neutral-200 text-sm text-neutral-400">
        点击“发送”查看响应（Ctrl+Enter）
      </div>
    )
  }

  const result = run.result
  const resp = result?.response

  return (
    <div className="flex min-h-0 flex-1 flex-col border-t border-neutral-200">
      {/* 状态行（S1） */}
      <div className="flex items-center gap-3 border-b border-neutral-200 px-3 py-1.5 text-xs">
        {run.running ? (
          <span className="text-blue-600">
            发送中… {run.receivedBytes > 0 && `已接收 ${formatSize(run.receivedBytes)}`}
          </span>
        ) : resp ? (
          <>
            <StatusBadge status={resp.status} />
            <span className="text-neutral-600">{resp.reason}</span>
            <span className="text-neutral-500">{resp.totalMs} ms</span>
            <span className="text-neutral-500">{formatSize(resp.bodyBytes)}</span>
            {resp.bodyTruncated && <span className="text-amber-600">响应体已截断</span>}
          </>
        ) : (
          <span className="text-red-600">{result?.error ?? '发送失败'}</span>
        )}
        {run.running && (
          <button
            className="ml-auto rounded px-2 py-0.5 text-red-600 hover:bg-red-50"
            onClick={() => cancel(tab.id)}
          >
            取消
          </button>
        )}
      </div>

      {result && !run.running && (
        <>
          {result.issues.length > 0 && (
            <div className="border-b border-neutral-200 bg-amber-50 px-3 py-1 text-[11px] text-amber-700">
              变量问题：
              {result.issues
                .map((i) => `${i.kind === 'undefinedVariable' ? '未定义' : i.kind} {{${i.name}}}`)
                .join('、')}
            </div>
          )}

          <div className="flex gap-1 border-b border-neutral-200 px-3 pt-1.5 text-xs">
            {(
              [
                ['body', '响应体'],
                ['headers', `响应头${resp ? ` (${resp.headers.length})` : ''}`],
                ['actual', '实际发出的请求'],
                ...(resp && resp.redirectHops.length > 0
                  ? ([['redirects', `重定向 (${resp.redirectHops.length})`]] as [
                      typeof subPanel,
                      string,
                    ][])
                  : []),
              ] as [typeof subPanel, string][]
            ).map(([key, label]) => (
              <button
                key={key}
                className={`rounded-t px-2.5 py-1.5 ${
                  subPanel === key
                    ? 'border-x border-t border-neutral-200 bg-white font-medium'
                    : 'text-neutral-500 hover:text-neutral-800'
                }`}
                onClick={() => setSubPanel(key)}
              >
                {label}
              </button>
            ))}
            {run.body && (
              <button
                className="my-0.5 ml-auto rounded px-2 py-1 text-blue-600 hover:bg-blue-50"
                onClick={() => void saveBody(run.runId!)}
              >
                保存响应
              </button>
            )}
          </div>
          <div className="min-h-0 flex-1 overflow-auto bg-white">
            {subPanel === 'body' && <BodyView run={run} />}
            {subPanel === 'headers' && resp && (
              <table className="w-full text-xs">
                <tbody>
                  {resp.headers.map(([k, v], i) => (
                    <tr key={i} className="border-b border-neutral-100">
                      <td className="w-72 px-3 py-1 font-mono text-neutral-600">{k}</td>
                      <td className="px-3 py-1 font-mono">{v}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            {subPanel === 'actual' && <ActualView result={result} />}
            {subPanel === 'redirects' && resp && (
              <ul className="p-3 font-mono text-xs">
                {resp.redirectHops.map((h, i) => (
                  <li key={i} className="py-0.5">
                    <span className="mr-2 text-neutral-500">{h.status}</span>
                    {h.location}
                  </li>
                ))}
              </ul>
            )}
          </div>
        </>
      )}
    </div>
  )
}

function StatusBadge(props: { status: number }) {
  const { status } = props
  const cls =
    status >= 200 && status < 300
      ? 'bg-green-100 text-green-700'
      : status >= 300 && status < 400
        ? 'bg-blue-100 text-blue-700'
        : status >= 400 && status < 500
          ? 'bg-amber-100 text-amber-700'
          : 'bg-red-100 text-red-700'
  return <span className={`rounded px-2 py-0.5 font-semibold ${cls}`}>{status}</span>
}

function BodyView(props: {
  run: { body?: Uint8Array; bodyText?: string; result?: import('../../api/types').RunResult }
}) {
  const { run } = props
  const [pretty, setPretty] = useState(true)
  const resp = run.result?.response

  // 大响应体降级（LP2-22，技术文档 8.5）：超过 2 MiB 只提供 Raw 视图
  const tooBig = (run.body?.length ?? 0) > 2 * 1024 * 1024

  const text = run.bodyText ?? ''
  const prettyText = useMemo(() => {
    if (tooBig) return null
    try {
      const parsed: unknown = JSON.parse(text)
      if (typeof parsed === 'object' && parsed !== null) {
        return JSON.stringify(parsed, null, 2)
      }
    } catch {
      // 不是 JSON
    }
    return null
  }, [text, tooBig])

  if (!run.body) {
    return <div className="p-3 text-xs text-neutral-400">（无响应体）</div>
  }
  if (resp?.isBinary) {
    return (
      <div className="p-3 text-xs text-neutral-500">
        二进制响应（{resp.contentType ?? '未知类型'}，{formatSize(run.body.length)}
        ）——可点“保存响应”存到文件。
      </div>
    )
  }

  return (
    <div className="relative">
      <div className="absolute right-2 top-1 z-10 flex gap-1">
        {tooBig && (
          <span className="rounded bg-amber-50 px-2 py-0.5 text-[11px] text-amber-600">
            超过 2 MiB，仅 Raw 视图
          </span>
        )}
        {prettyText !== null && (
          <button
            className={`rounded px-2 py-0.5 text-[11px] ${
              pretty ? 'bg-blue-600 text-white' : 'bg-neutral-200 hover:bg-neutral-300'
            }`}
            onClick={() => setPretty((v) => !v)}
          >
            {pretty ? 'Raw' : 'Pretty'}
          </button>
        )}
        <button
          className="rounded bg-neutral-200 px-2 py-0.5 text-[11px] hover:bg-neutral-300"
          onClick={() => void navigator.clipboard.writeText(text)}
        >
          复制
        </button>
      </div>
      <pre className="whitespace-pre-wrap break-all p-3 pt-8 font-mono text-xs">
        {prettyText !== null && pretty ? prettyText : text}
      </pre>
    </div>
  )
}

function ActualView(props: { result: import('../../api/types').RunResult }) {
  const { actualRequest } = props.result
  const [showBody, setShowBody] = useState(false)
  return (
    <div className="p-3 font-mono text-xs">
      <div className="py-0.5">
        <span className="font-semibold">{actualRequest.method}</span>{' '}
        <span className="text-blue-700">{actualRequest.url}</span>
      </div>
      <table className="mt-2 w-full">
        <tbody>
          {actualRequest.headers.map(([k, v], i) => (
            <tr key={i} className="border-b border-neutral-100">
              <td className="w-72 py-0.5 text-neutral-600">{k}</td>
              <td className="py-0.5">{v}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {actualRequest.bodyPreview && (
        <div className="mt-2">
          <button className="text-blue-600 hover:underline" onClick={() => setShowBody((v) => !v)}>
            {showBody ? '隐藏' : '查看'}请求体（{actualRequest.bodyKind}）
          </button>
          {showBody && (
            <pre className="mt-1 whitespace-pre-wrap break-all bg-neutral-50 p-2">
              {actualRequest.bodyPreview}
            </pre>
          )}
        </div>
      )}
    </div>
  )
}

async function saveBody(runId: number) {
  const { save } = await import('@tauri-apps/plugin-dialog')
  const path = await save({ title: '保存响应体' })
  if (path) {
    await api.saveResponseBody(runId, path)
  }
}

function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`
}
