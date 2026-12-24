import { useEffect, useRef, useState } from 'react'

/** 轻量输入对话框。Tauri 的 WebView 不支持 window.prompt，用这个替代。 */
export default function Prompt(props: {
  title: string
  placeholder?: string
  initialValue?: string
  onOk: (value: string) => void
  onCancel: () => void
}) {
  const [value, setValue] = useState(props.initialValue ?? '')
  const ref = useRef<HTMLInputElement>(null)

  useEffect(() => {
    ref.current?.focus()
  }, [])

  const submit = () => {
    const v = value.trim()
    if (v) props.onOk(v)
  }

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/30">
      <div className="w-80 rounded-lg border border-neutral-200 bg-white p-4 shadow-lg">
        <div className="mb-2 text-sm font-medium">{props.title}</div>
        <input
          ref={ref}
          className="w-full rounded border border-neutral-300 px-2 py-1 text-sm outline-none focus:border-blue-500"
          placeholder={props.placeholder}
          value={value}
          onChange={(e) => setValue(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') submit()
            if (e.key === 'Escape') props.onCancel()
          }}
        />
        <div className="mt-3 flex justify-end gap-2 text-sm">
          <button className="rounded px-3 py-1 hover:bg-neutral-100" onClick={props.onCancel}>
            取消
          </button>
          <button
            className="rounded bg-blue-600 px-3 py-1 text-white hover:bg-blue-700 disabled:opacity-50"
            disabled={!value.trim()}
            onClick={submit}
          >
            确定
          </button>
        </div>
      </div>
    </div>
  )
}
