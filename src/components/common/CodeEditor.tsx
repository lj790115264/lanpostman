import { useEffect, useRef } from 'react'
import { basicSetup } from 'codemirror'
import { EditorView, placeholder } from '@codemirror/view'
import { javascript } from '@codemirror/lang-javascript'

/**
 * CodeMirror 6 编辑器（LP4-09，技术文档 8.2 代码编辑器选型）。
 *
 * 非受控：初始 doc 由 props.value 提供，之后编辑产生的变更经
 * onChange 上报；外部 value 变化不回写（避免光标跳动）。
 * 需要整体替换内容时用 key 重建实例。
 */
export default function CodeEditor(props: {
  value: string
  placeholder?: string
  height?: string
  onChange: (value: string) => void
}) {
  const { value, placeholder: ph, height = '320px', onChange } = props
  const hostRef = useRef<HTMLDivElement>(null)
  // onChange 存 ref：监听器绑定实例生命周期，不因父组件重渲染而重建
  const onChangeRef = useRef(onChange)
  onChangeRef.current = onChange

  useEffect(() => {
    const host = hostRef.current
    if (!host) return
    const view = new EditorView({
      doc: value,
      extensions: [
        basicSetup,
        javascript(),
        EditorView.lineWrapping,
        ph ? placeholder(ph) : [],
        EditorView.updateListener.of((update) => {
          if (update.docChanged) {
            onChangeRef.current(update.state.doc.toString())
          }
        }),
        EditorView.theme({
          '&': { fontSize: '12px', height },
          '.cm-scroller': { overflow: 'auto' },
          '.cm-content': { padding: '6px 0' },
          '&.cm-focused': { outline: 'none' },
        }),
      ],
      parent: host,
    })
    return () => view.destroy()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  return <div ref={hostRef} className="h-full min-h-0 overflow-hidden border-0" />
}
