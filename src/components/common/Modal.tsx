import type { ReactNode } from 'react'

/** 轻量模态框（Tauri WebView 无 window.confirm/prompt，统一用这个）。 */
export default function Modal(props: {
  title: string
  width?: string
  onClose: () => void
  children: ReactNode
}) {
  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/30"
      onClick={props.onClose}
    >
      <div
        className={`flex max-h-[85vh] flex-col rounded-lg border border-neutral-200 bg-white shadow-lg ${props.width ?? 'w-[560px]'}`}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center border-b border-neutral-200 px-4 py-2.5 text-sm font-medium">
          {props.title}
          <button
            className="ml-auto rounded px-2 py-0.5 text-neutral-400 hover:bg-neutral-100 hover:text-neutral-700"
            onClick={props.onClose}
          >
            ×
          </button>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto p-4">{props.children}</div>
      </div>
    </div>
  )
}
