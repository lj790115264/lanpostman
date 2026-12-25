import { useEffect, useMemo, useRef, useState } from 'react'
import * as api from '../../api/commands'
import { useRunStore, type RunState } from '../../stores/run'
import { useWorkspaceStore } from '../../stores/workspace'
import type { RequestTab } from '../../stores/tabs'
import type { VarWrite } from '../../api/types'
import { describeAssertRule } from '../request/RulesPanels'

type SubPanel = 'body' | 'headers' | 'actual' | 'redirects' | 'console' | 'results'

/** 发送状态行 + 响应视图（LP2-15~17；控制台与变量写入 LP4-09）。 */
export function ResponseArea(props: { tab: RequestTab }) {
  const { tab } = props
  const run = useRunStore((s) => s.runs[tab.id])
  const cancel = useRunStore((s) => s.cancel)
  const [subPanel, setSubPanel] = useState<SubPanel>('body')

  const result = run?.result
  const resp = result?.response
  const done = !!result && !run.running
  const scriptError = result?.outcome === 'scriptError'

  // 脚本报错时自动切到控制台（验收：错误在响应区醒目提示）
  useEffect(() => {
    if (scriptError) setSubPanel('console')
  }, [scriptError])

  if (!run || (!run.running && !result)) {
    return (
      <div className="flex min-h-32 items-center justify-center border-t border-neutral-200 text-sm text-neutral-400">
        点击“发送”查看响应（Ctrl+Enter）
      </div>
    )
  }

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
            <AssertSummary result={result} />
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

      {/* 脚本报错醒目提示（LP4-09，技术文档 6.6） */}
      {scriptError && (
        <div className="border-b border-red-200 bg-red-50 px-3 py-2 text-xs text-red-700">
          <div className="flex items-center gap-2 font-semibold">
            <span>⚠ 脚本执行失败，请求未发送</span>
            <button
              className="rounded bg-red-100 px-2 py-0.5 text-[11px] font-normal hover:bg-red-200"
              onClick={() => setSubPanel('console')}
            >
              查看控制台
            </button>
          </div>
          <pre className="mt-1 max-h-32 overflow-auto whitespace-pre-wrap font-mono text-[11px] text-red-600">
            {result?.error}
          </pre>
        </div>
      )}

      {done && result.issues.length > 0 && (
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
            ...(done ? ([['body', '响应体']] as [SubPanel, string][]) : []),
            ...(done && resp
              ? ([['headers', `响应头 (${resp.headers.length})`]] as [SubPanel, string][])
              : []),
            ...(done ? ([['actual', '实际发出的请求']] as [SubPanel, string][]) : []),
            ...(done && resp && resp.redirectHops.length > 0
              ? ([['redirects', `重定向 (${resp.redirectHops.length})`]] as [SubPanel, string][])
              : []),
            [
              'console',
              run.console.length > 0 ? `控制台 (${run.console.length})` : '控制台',
            ] as [SubPanel, string],
            // 断言结果 tab（LP4-10）：有提取或断言时显示，失败数标红
            ...(done && (result.assertions.length > 0 || result.extracts.length > 0)
              ? ([
                  [
                    'results',
                    assertTabLabel(result.assertions, result.extracts),
                  ],
                ] as [SubPanel, string][])
              : []),
          ] as [SubPanel, string][]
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
        {done && run.body && (
          <button
            className="my-0.5 ml-auto rounded px-2 py-1 text-blue-600 hover:bg-blue-50"
            onClick={() => void saveBody(run.runId!)}
          >
            保存响应
          </button>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-auto bg-white">
        {subPanel === 'console' && <ConsoleView run={run} tab={tab} />}
        {done && subPanel === 'body' && <BodyView run={run} />}
        {done && subPanel === 'headers' && resp && (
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
        {done && subPanel === 'actual' && result && <ActualView result={result} />}
        {done && subPanel === 'redirects' && resp && (
          <ul className="p-3 font-mono text-xs">
            {resp.redirectHops.map((h, i) => (
              <li key={i} className="py-0.5">
                <span className="mr-2 text-neutral-500">{h.status}</span>
                {h.location}
              </li>
            ))}
          </ul>
        )}
        {done && subPanel === 'results' && result && (
          <ResultsPanel
            assertions={result.assertions}
            extracts={result.extracts}
            assertRules={tab.doc.assert}
            extractRules={tab.doc.extract}
          />
        )}
      </div>
    </div>
  )
}

/** 脚本控制台（LP4-09）：分级显示、实时条目、清空、复制；下方为变量写入。 */
function ConsoleView(props: { run: RunState; tab: RequestTab }) {
  const { run, tab } = props
  const entries = run.console
  const [persisted, setPersisted] = useState<Set<string>>(new Set())
  const [persistError, setPersistError] = useState<string | null>(null)

  const copyAll = () =>
    navigator.clipboard.writeText(
      entries.map((e) => `[${e.level}] ${formatAt(e.atMs)} ${e.text}`).join('\n'),
    )

  // “写入文件”（技术文档 6.2）：把覆盖层里脚本写的值落回对应文件
  const persist = async (w: VarWrite) => {
    setPersistError(null)
    const { selectedEnv, snapshot } = useWorkspaceStore.getState()
    if (w.scope === 'environment' && !selectedEnv) {
      setPersistError('环境作用域需要先在顶部选择环境')
      return
    }
    let collectionDir: string | undefined
    if (w.scope === 'collection') {
      const p = (tab.path ?? '').replace(/[\\/]+/g, '/')
      collectionDir = (snapshot?.collections ?? []).find((c) =>
        p.startsWith(c.path.replace(/[\\/]+/g, '/') + '/'),
      )?.path
      if (!collectionDir) {
        setPersistError('找不到请求所属的集合目录')
        return
      }
    }
    try {
      await api.persistOverlay(w.scope, {
        envName: selectedEnv ?? undefined,
        key: w.key,
        collectionDir,
      })
      setPersisted((s) => new Set(s).add(`${w.scope}:${w.key}`))
    } catch (err) {
      setPersistError((err as Error).message)
    }
  }

  return (
    <div className="text-xs">
      <div className="sticky top-0 flex items-center gap-2 border-b border-neutral-100 bg-white px-2 py-1">
        <span className="text-[11px] text-neutral-400">脚本控制台（{entries.length} 条）</span>
        <button
          className="rounded px-1.5 py-0.5 text-[11px] text-neutral-500 hover:bg-neutral-100"
          onClick={copyAll}
          disabled={entries.length === 0}
        >
          复制
        </button>
        <button
          className="rounded px-1.5 py-0.5 text-[11px] text-neutral-500 hover:bg-neutral-100"
          onClick={() => useRunStore.getState().clearConsole(tab.id)}
          disabled={entries.length === 0}
        >
          清空
        </button>
      </div>
      {entries.length === 0 ? (
        <div className="p-3 text-neutral-400">（暂无输出。脚本里的 console.log / sendRequest 会显示在这里）</div>
      ) : (
        <div className="font-mono">
          {entries.map((e, i) => (
            <div key={i} className="flex gap-2 border-b border-neutral-50 px-2 py-1">
              <span className="w-16 shrink-0 text-right text-[10px] text-neutral-400">
                {formatAt(e.atMs)}
              </span>
              <span className={`w-10 shrink-0 text-[10px] uppercase ${LEVEL_CLS[e.level] ?? 'text-neutral-500'}`}>
                {e.level}
              </span>
              <span className={`min-w-0 whitespace-pre-wrap break-all ${LEVEL_CLS[e.level] ?? 'text-neutral-700'}`}>
                {e.text}
              </span>
            </div>
          ))}
        </div>
      )}

      {/* 变量写入展示与“写入文件”（LP4-09） */}
      {(run.varWrites?.length ?? 0) > 0 && (
        <div className="border-t border-neutral-200">
          <div className="bg-neutral-50 px-2 py-1 text-[11px] text-neutral-500">
            脚本写入的变量（存在覆盖层里，未写入文件；切换环境后仍生效）
          </div>
          {run.varWrites!.map((w, i) => {
            const isPersisted = persisted.has(`${w.scope}:${w.key}`)
            return (
              <div key={i} className="flex items-center gap-2 border-b border-neutral-100 px-2 py-1">
                <span className="w-20 shrink-0 rounded bg-neutral-100 px-1 text-center text-[10px] text-neutral-500">
                  {w.scope}
                </span>
                <span className="shrink-0 font-mono text-neutral-700">{w.key}</span>
                <span className="min-w-0 flex-1 truncate font-mono text-neutral-500">
                  {w.value === undefined ? '（已删除）' : w.value}
                </span>
                {w.value !== undefined && (
                  <button
                    className={`shrink-0 rounded px-1.5 py-0.5 text-[11px] ${
                      isPersisted
                        ? 'text-green-600'
                        : 'text-blue-600 hover:bg-blue-50'
                    }`}
                    disabled={isPersisted}
                    title="把这个值写回对应作用域的文件"
                    onClick={() => void persist(w)}
                  >
                    {isPersisted ? '已写入' : '写入文件'}
                  </button>
                )}
              </div>
            )
          })}
          {persistError && (
            <div className="px-2 py-1 text-[11px] text-red-600">{persistError}</div>
          )}
        </div>
      )}
    </div>
  )
}

const LEVEL_CLS: Record<string, string> = {
  log: 'text-neutral-600',
  info: 'text-neutral-600',
  warn: 'text-amber-600',
  error: 'text-red-600',
}

/** 状态行的断言摘要（LP4-10，技术文档 8.2 布局：断言 2/2 通过）。 */
function AssertSummary(props: { result?: import('../../api/types').RunResult }) {
  const { result } = props
  const assertions = result?.assertions ?? []
  if (assertions.length === 0) return null
  const passed = assertions.filter((a) => a.ok).length
  const allPass = passed === assertions.length
  return (
    <span className={allPass ? 'text-green-600' : 'text-red-600'}>
      断言 {passed}/{assertions.length} 通过
    </span>
  )
}

/** 断言结果 tab 的标签：显示通过计数（失败在面板内容里高亮）。 */
function assertTabLabel(
  assertions: import('../../api/types').RunResult['assertions'],
  _extracts: import('../../api/types').RunResult['extracts'],
): string {
  const passed = assertions.filter((a) => a.ok).length
  return `断言结果 ${passed}/${assertions.length}`
}

/** 提取与断言的结果面板（LP4-10）：通过/失败计数、每条实际值、失败高亮。 */
function ResultsPanel(props: {
  assertions: import('../../api/types').RunResult['assertions']
  extracts: import('../../api/types').RunResult['extracts']
  assertRules: RequestTab['doc']['assert']
  extractRules: RequestTab['doc']['extract']
}) {
  const { assertions, extracts, assertRules, extractRules } = props
  const passed = assertions.filter((a) => a.ok).length
  const failed = assertions.length - passed

  return (
    <div className="text-xs">
      {extracts.length > 0 && (
        <div className="border-b border-neutral-200">
          <div className="bg-neutral-50 px-2 py-1 text-[11px] text-neutral-500">
            提取结果（{extracts.filter((e) => e.ok).length}/{extracts.length} 成功）
          </div>
          {extracts.map((e, i) => (
            <div
              key={i}
              className={`flex items-center gap-2 border-b border-neutral-50 px-2 py-1 ${
                e.ok ? '' : 'bg-red-50'
              }`}
            >
              <span className={e.ok ? 'text-green-600' : 'text-red-600'}>{e.ok ? '✓' : '✕'}</span>
              <span className="font-mono text-neutral-700">
                {extractRules[i] ? `${extractRules[i].jsonPath} → ` : ''}
                {e.variable}
              </span>
              {!e.ok && e.error && <span className="text-red-600">{e.error}</span>}
            </div>
          ))}
        </div>
      )}

      {assertions.length > 0 && (
        <div>
          <div className="flex items-center gap-2 bg-neutral-50 px-2 py-1 text-[11px] text-neutral-500">
            <span>
              断言 {passed}/{assertions.length} 通过
            </span>
            {failed > 0 && <span className="text-red-600">失败 {failed} 条</span>}
          </div>
          {assertions.map((a, i) => (
            <div
              key={i}
              className={`flex flex-wrap items-center gap-2 border-b border-neutral-50 px-2 py-1 ${
                a.ok ? '' : 'bg-red-50'
              }`}
            >
              <span className={a.ok ? 'text-green-600' : 'text-red-600'}>{a.ok ? '✓' : '✕'}</span>
              <span className={a.ok ? 'text-neutral-700' : 'font-medium text-red-700'}>
                {assertRules[i] ? describeAssertRule(assertRules[i]) : (a.name ?? `断言 #${i + 1}`)}
              </span>
              {a.actual !== undefined && a.actual !== null && (
                <span className="font-mono text-neutral-500">
                  实际值：<span className="text-neutral-700">{a.actual}</span>
                </span>
              )}
              {!a.ok && a.message && <span className="text-red-600">{a.message}</span>}
            </div>
          ))}
        </div>
      )}
    </div>
  )
}

function formatAt(atMs: number): string {
  return `+${(atMs / 1000).toFixed(2)}s`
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

function BodyView(props: { run: RunState }) {
  const { run } = props
  const [pretty, setPretty] = useState(true)
  const resp = run.result?.response

  // 大响应体（LP6-01，技术文档 8.6）：超过 2 MiB 用窗格渲染，可滚动可搜索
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
      {tooBig ? (
        <LargeBodyView text={text} />
      ) : (
        <pre className="whitespace-pre-wrap break-all p-3 pt-8 font-mono text-xs">
          {prettyText !== null && pretty ? prettyText : text}
        </pre>
      )}
    </div>
  )
}

/** 大响应体窗格渲染（LP6-01）：content-visibility 跳过屏外渲染，搜索可跳转。 */
function LargeBodyView(props: { text: string }) {
  const { text } = props
  const [query, setQuery] = useState('')
  const [hitIndex, setHitIndex] = useState(-1)
  const containerRef = useRef<HTMLDivElement>(null)

  // 每块 500 行，浏览器对屏外块跳过渲染（content-visibility: auto）
  const chunks = useMemo(() => {
    const lines = text.split('\n')
    const out: [number, string][] = []
    for (let i = 0; i < lines.length; i += 500) {
      out.push([i, lines.slice(i, i + 500).join('\n')])
    }
    return out
  }, [text])

  const search = () => {
    if (!query) {
      setHitIndex(-1)
      return
    }
    const lines = text.split('\n')
    const idx = lines.findIndex((l) => l.includes(query))
    setHitIndex(idx)
    if (idx >= 0) {
      const chunkEl = containerRef.current?.querySelector(`[data-line="${idx}"]`)
      chunkEl?.scrollIntoView({ block: 'start' })
    }
  }

  return (
    <div>
      <div className="sticky top-0 z-10 flex items-center gap-2 border-b border-neutral-100 bg-white px-2 py-1">
        <span className="text-[11px] text-neutral-400">{formatSize(text.length)}（窗格渲染）</span>
        <input
          className="w-56 rounded border border-neutral-300 px-2 py-0.5 font-mono text-[11px] outline-none focus:border-blue-500"
          placeholder="在响应中搜索…"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') search()
          }}
        />
        <button
          className="rounded px-1.5 py-0.5 text-[11px] text-blue-600 hover:bg-blue-50"
          onClick={search}
        >
          搜索
        </button>
        {hitIndex >= 0 && (
          <span className="text-[11px] text-green-600">第 {hitIndex + 1} 行命中</span>
        )}
        {query && hitIndex < 0 && (
          <span className="text-[11px] text-neutral-400">未找到</span>
        )}
      </div>
      <div ref={containerRef} className="p-3 font-mono text-xs">
        {chunks.map(([startLine, content]) => (
          <pre
            key={startLine}
            data-line={startLine}
            className={`whitespace-pre-wrap break-all ${hitIndex >= 0 && startLine <= hitIndex && hitIndex < startLine + 500 ? 'bg-yellow-50' : ''}`}
            style={{ contentVisibility: 'auto', containIntrinsicSize: 'auto 500px' }}
          >
            {content}
          </pre>
        ))}
      </div>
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
