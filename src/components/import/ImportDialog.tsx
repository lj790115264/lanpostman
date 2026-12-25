import { useState } from 'react'
import * as api from '../../api/commands'
import type { ImportEnvResult, ImportIssue, ImportPlan, ImportReport } from '../../api/types'
import { useWorkspaceStore } from '../../stores/workspace'
import Modal from '../common/Modal'
import { useTabsStore } from '../../stores/tabs'

/**
 * 统一导入对话框（LP5-05，技术文档 6.9）。
 *
 * 三个入口：Postman 集合（预览 → 确认目标目录 → 提交 → 报告）、
 * Postman 环境（直接写入 environments/）、cURL（解析为未保存请求）。
 */

type Mode = 'collection' | 'environment' | 'curl'

export default function ImportDialog(props: { onClose: () => void }) {
  const [mode, setMode] = useState<Mode>('collection')
  return (
    <Modal title="导入" width="w-[760px]" onClose={props.onClose}>
      <div className="mb-3 flex gap-1 text-xs">
        {(
          [
            ['collection', 'Postman 集合'],
            ['environment', 'Postman 环境'],
            ['curl', 'cURL 命令'],
          ] as [Mode, string][]
        ).map(([m, label]) => (
          <button
            key={m}
            className={`rounded px-3 py-1.5 ${mode === m ? 'bg-blue-600 text-white' : 'bg-neutral-100 hover:bg-neutral-200'}`}
            onClick={() => setMode(m)}
          >
            {label}
          </button>
        ))}
      </div>
      {mode === 'collection' && <CollectionImport onClose={props.onClose} />}
      {mode === 'environment' && <EnvironmentImport onClose={props.onClose} />}
      {mode === 'curl' && <CurlImport onClose={props.onClose} />}
    </Modal>
  )
}

/** 选择 JSON 文件（读原文填入文本框）。 */
async function pickJson(setText: (t: string) => void) {
  const { open } = await import('@tauri-apps/plugin-dialog')
  const picked = await open({
    title: '选择导出的 JSON 文件',
    filters: [{ name: 'JSON', extensions: ['json'] }],
  })
  if (typeof picked === 'string') {
    const text = await api.readDocumentRaw(picked)
    setText(text)
  }
}

/** 文件选择输入：粘贴 JSON 或从文件读。 */
function JsonInput(props: {
  value: string
  placeholder: string
  onChange: (v: string) => void
}) {
  return (
    <div>
      <textarea
        className="h-44 w-full resize-y rounded border border-neutral-300 p-2 font-mono text-xs outline-none focus:border-blue-500"
        placeholder={props.placeholder}
        value={props.value}
        onChange={(e) => props.onChange(e.target.value)}
        spellCheck={false}
      />
      <button
        className="mt-1 rounded px-2 py-1 text-[11px] text-blue-600 hover:bg-blue-50"
        onClick={() => void pickJson(props.onChange)}
      >
        选择 JSON 文件…
      </button>
    </div>
  )
}

/** Postman 集合：预览 → 提交 → 报告。 */
function CollectionImport(props: { onClose: () => void }) {
  const { root } = useWorkspaceStore()
  const [text, setText] = useState('')
  const [plan, setPlan] = useState<ImportPlan | null>(null)
  const [targetDir, setTargetDir] = useState('')
  const [report, setReport] = useState<ImportReport | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const doPreview = async () => {
    setBusy(true)
    setError(null)
    try {
      const p = await api.importPreview(root!, text)
      setPlan(p)
      setTargetDir(p.targetDir)
    } catch (e) {
      setError((e as Error).message)
    }
    setBusy(false)
  }

  const doCommit = async () => {
    if (!plan) return
    setBusy(true)
    setError(null)
    try {
      const r = await api.importCommit({ ...plan, targetDir })
      setReport(r)
      // 刷新工作区树
      void useWorkspaceStore.getState().rescan()
    } catch (e) {
      setError((e as Error).message)
    }
    setBusy(false)
  }

  if (report) {
    return (
      <div className="text-xs">
        <div className="mb-2 rounded bg-green-50 px-3 py-2 text-green-700">
          导入完成：写入 {report.written.length} 个文件
        </div>
        <IssueList issues={report.issues} />
        <div className="mt-2 max-h-48 overflow-auto rounded bg-neutral-50 p-2">
          {report.written.map((w, i) => (
            <div key={i} className="flex items-center gap-2 border-b border-neutral-100 py-0.5 font-mono text-[11px]">
              <span className="flex-1 truncate" title={w.path}>{w.path}</span>
              {w.renamedFrom && (
                <span className="text-amber-600" title={`原名 ${w.renamedFrom}`}>
                  改名自 {w.renamedFrom}
                </span>
              )}
            </div>
          ))}
        </div>
        <div className="mt-3 flex justify-end">
          <button
            className="rounded bg-blue-600 px-4 py-1.5 text-sm text-white hover:bg-blue-700"
            onClick={props.onClose}
          >
            完成
          </button>
        </div>
      </div>
    )
  }

  if (plan) {
    const byKind = groupBy(plan.files, (f) => f.kind)
    return (
      <div className="text-xs">
        <div className="mb-2 flex flex-wrap items-center gap-2">
          <span className="text-neutral-500">目标目录</span>
          <input
            className="min-w-0 flex-1 rounded border border-neutral-300 px-2 py-1 font-mono outline-none focus:border-blue-500"
            value={targetDir}
            onChange={(e) => setTargetDir(e.target.value)}
          />
        </div>
        <div className="max-h-56 overflow-auto rounded border border-neutral-200">
          {(['collection', 'folder', 'request'] as const).map((kind) =>
            (byKind[kind] ?? []).map((f, i) => (
              <div
                key={`${kind}-${i}`}
                className="flex items-center gap-2 border-b border-neutral-100 px-2 py-1 font-mono text-[11px]"
              >
                <span className="w-14 shrink-0 text-neutral-400">
                  {kind === 'collection' ? '集合' : kind === 'folder' ? '文件夹' : '请求'}
                </span>
                <span className="flex-1 truncate" title={f.path}>{f.path}</span>
                {f.renamedFrom && (
                  <span className="shrink-0 text-amber-600">改名自 {f.renamedFrom}</span>
                )}
              </div>
            )),
          )}
        </div>
        <div className="mt-1 text-[11px] text-neutral-400">
          共 {plan.files.length} 个文件；已存在的文件不会被覆盖，自动追加序号。
        </div>
        <div className="mt-2">
          <IssueList issues={plan.issues} />
        </div>
        {error && <div className="mt-2 text-red-600">{error}</div>}
        <div className="mt-3 flex justify-end gap-2">
          <button
            className="rounded px-4 py-1.5 text-sm hover:bg-neutral-100"
            onClick={() => setPlan(null)}
          >
            返回
          </button>
          <button
            className="rounded bg-blue-600 px-4 py-1.5 text-sm text-white hover:bg-blue-700 disabled:opacity-50"
            disabled={busy}
            onClick={() => void doCommit()}
          >
            {busy ? '导入中…' : '确认导入'}
          </button>
        </div>
      </div>
    )
  }

  return (
    <div className="text-xs">
      <p className="mb-2 text-[11px] text-neutral-400">
        支持 Postman Collection v2.0 / v2.1（导出里的文件夹、请求、变量、认证、脚本都会导入；
        不兼容的内容原文保留并在报告里提示）。
      </p>
      <JsonInput
        value={text}
        placeholder='{"info": { "name": "...", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json" }, ...}'
        onChange={setText}
      />
      {error && <div className="mt-2 text-red-600">{error}</div>}
      <div className="mt-3 flex justify-end">
        <button
          className="rounded bg-blue-600 px-4 py-1.5 text-sm text-white hover:bg-blue-700 disabled:opacity-50"
          disabled={!text.trim() || !root || busy}
          onClick={() => void doPreview()}
        >
          {busy ? '解析中…' : '预览导入'}
        </button>
      </div>
    </div>
  )
}

/** Postman 环境导入。 */
function EnvironmentImport(props: { onClose: () => void }) {
  const { root, refreshEnvList } = useWorkspaceStore()
  const [text, setText] = useState('')
  const [result, setResult] = useState<ImportEnvResult | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const doImport = async () => {
    setBusy(true)
    setError(null)
    try {
      const r = await api.importPostmanEnvironment(root!, text)
      setResult(r)
      void refreshEnvList()
    } catch (e) {
      setError((e as Error).message)
    }
    setBusy(false)
  }

  if (result) {
    return (
      <div className="text-xs">
        <div className="mb-2 rounded bg-green-50 px-3 py-2 text-green-700">
          环境已导入：{result.name}（{result.path}）
        </div>
        <IssueList issues={result.issues} />
        <div className="mt-3 flex justify-end">
          <button
            className="rounded bg-blue-600 px-4 py-1.5 text-sm text-white hover:bg-blue-700"
            onClick={props.onClose}
          >
            完成
          </button>
        </div>
      </div>
    )
  }

  return (
    <div className="text-xs">
      <p className="mb-2 text-[11px] text-neutral-400">
        Postman 导出的环境文件（{`{ name, values: [...] }`}）；禁用的变量会被丢弃并提示。
      </p>
      <JsonInput
        value={text}
        placeholder='{ "name": "dev", "values": [{ "key": "baseUrl", "value": "..." }] }'
        onChange={setText}
      />
      {error && <div className="mt-2 text-red-600">{error}</div>}
      <div className="mt-3 flex justify-end">
        <button
          className="rounded bg-blue-600 px-4 py-1.5 text-sm text-white hover:bg-blue-700 disabled:opacity-50"
          disabled={!text.trim() || !root || busy}
          onClick={() => void doImport()}
        >
          {busy ? '导入中…' : '导入环境'}
        </button>
      </div>
    </div>
  )
}

/** cURL 导入（LP2-20 原有流程）。 */
function CurlImport(props: { onClose: () => void }) {
  const [text, setText] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const doImport = async () => {
    setBusy(true)
    setError(null)
    try {
      const result = await api.parseCurl(text)
      const issuesText =
        result.issues.length > 0
          ? `导入提示：${result.issues.map((i) => i.message).join('；')}`
          : undefined
      useTabsStore.getState().openFromDoc(result.doc, 'cURL 导入', issuesText)
      props.onClose()
    } catch (e) {
      setError((e as Error).message)
    }
    setBusy(false)
  }

  return (
    <div className="text-xs">
      <textarea
        className="h-40 w-full resize-y rounded border border-neutral-300 p-2 font-mono text-xs outline-none focus:border-blue-500"
        placeholder={'curl -X POST https://api.example.com/users \\\n  -H "Content-Type: application/json" \\\n  -d \'{"name": "tom"}\''}
        value={text}
        onChange={(e) => setText(e.target.value)}
        spellCheck={false}
      />
      {error && <div className="mt-2 text-red-600">{error}</div>}
      <div className="mt-3 flex justify-end">
        <button
          className="rounded bg-blue-600 px-4 py-1.5 text-sm text-white hover:bg-blue-700 disabled:opacity-50"
          disabled={!text.trim() || busy}
          onClick={() => void doImport()}
        >
          {busy ? '解析中…' : '导入为请求'}
        </button>
      </div>
      <p className="mt-2 text-[11px] text-neutral-400">
        支持 -X/-H/-d/--json/-F/-u/-b/-L/-k 等；未识别的选项会忽略并在导入后提示。
      </p>
    </div>
  )
}

/** 问题列表：级别图例 + 逐条 + 复制为 Markdown。 */
function IssueList(props: { issues: ImportIssue[] }) {
  const [copied, setCopied] = useState(false)
  if (props.issues.length === 0) return null
  const warnings = props.issues.filter((i) => i.level === 'warning').length
  const copyMd = () => {
    const md = props.issues
      .map((i) => `- [${i.level}] \`${i.code}\` ${i.path}：${i.message}`)
      .join('\n')
    void navigator.clipboard.writeText(md)
    setCopied(true)
  }
  return (
    <div className="rounded bg-amber-50 p-2">
      <div className="mb-1 flex items-center gap-2 text-[11px] text-amber-700">
        <span>
          {props.issues.length} 条提示{warnings > 0 && `（${warnings} 条警告）`}
        </span>
        <button
          className="ml-auto rounded px-1.5 py-0.5 hover:bg-amber-100"
          onClick={copyMd}
        >
          {copied ? '已复制' : '复制为 Markdown'}
        </button>
      </div>
      <div className="max-h-40 overflow-auto">
        {props.issues.map((i, idx) => (
          <div key={idx} className="border-b border-amber-100 py-0.5 text-[11px]">
            <span
              className={
                i.level === 'warning'
                  ? 'mr-1 font-medium text-amber-700'
                  : 'mr-1 text-neutral-500'
              }
            >
              {i.level === 'warning' ? '⚠' : 'ℹ'}
            </span>
            <span className="text-neutral-600">{i.path}：</span>
            <span className="text-neutral-700">{i.message}</span>
          </div>
        ))}
      </div>
    </div>
  )
}

function groupBy<T>(list: T[], key: (t: T) => string): Record<string, T[]> {
  const out: Record<string, T[]> = {}
  for (const item of list) {
    const k = key(item)
    ;(out[k] ??= []).push(item)
  }
  return out
}
