import { useState } from 'react'
import * as api from '../../api/commands'
import type { IpcError } from '../../api/types'
import Modal from '../common/Modal'
import { useTabsStore } from '../../stores/tabs'

/** cURL 导入对话框（LP2-20）。 */
export default function CurlDialog(props: { onClose: () => void }) {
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
      setError((e as IpcError).message)
    }
    setBusy(false)
  }

  return (
    <Modal title="导入 cURL" width="w-[680px]" onClose={props.onClose}>
      <textarea
        className="h-40 w-full resize-y rounded border border-neutral-300 p-2 font-mono text-xs outline-none focus:border-blue-500"
        placeholder={'curl -X POST https://api.example.com/users \\\n  -H "Content-Type: application/json" \\\n  -d \'{"name": "tom"}\''}
        value={text}
        onChange={(e) => setText(e.target.value)}
        spellCheck={false}
      />
      {error && <div className="mt-2 text-xs text-red-600">{error}</div>}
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
    </Modal>
  )
}
