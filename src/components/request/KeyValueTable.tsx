import type { KeyValueRow } from '../../api/types'

/** 可编辑的键值表格（LP2-11，技术文档 5.2 的表格行）。 */
export default function KeyValueTable(props: {
  rows: KeyValueRow[]
  onChange: (rows: KeyValueRow[]) => void
  keyPlaceholder?: string
  valuePlaceholder?: string
}) {
  const { rows, onChange } = props

  const update = (index: number, patch: Partial<KeyValueRow>) => {
    const next = rows.map((r, i) => (i === index ? { ...r, ...patch } : r))
    onChange(next)
  }

  const remove = (index: number) => {
    onChange(rows.filter((_, i) => i !== index))
  }

  const add = () => {
    onChange([...rows, { key: '', value: '' }])
  }

  const inputCls =
    'w-full rounded border border-transparent bg-transparent px-1.5 py-1 text-xs outline-none hover:border-neutral-200 focus:border-blue-400 focus:bg-white'

  return (
    <div className="text-xs">
      <div className="flex items-center gap-2 border-b border-neutral-200 px-1.5 py-1 text-[11px] text-neutral-400">
        <span className="w-6">启用</span>
        <span className="flex-1">键</span>
        <span className="flex-1">值</span>
        <span className="flex-1">描述</span>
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
          <input
            className={`flex-1 font-mono ${inputCls}`}
            placeholder={props.keyPlaceholder ?? '键'}
            value={row.key}
            onChange={(e) => update(i, { key: e.target.value })}
          />
          <input
            className={`flex-1 font-mono ${inputCls}`}
            placeholder={props.valuePlaceholder ?? '值'}
            value={row.value}
            onChange={(e) => update(i, { value: e.target.value })}
          />
          <input
            className={`flex-1 ${inputCls}`}
            placeholder="描述"
            value={row.description ?? ''}
            onChange={(e) => update(i, { description: e.target.value || undefined })}
          />
          <button
            className="w-6 rounded text-neutral-400 hover:bg-red-50 hover:text-red-600"
            title="删除行"
            onClick={() => remove(i)}
          >
            ×
          </button>
        </div>
      ))}
      <button
        className="px-1.5 py-1 text-[11px] text-blue-600 hover:bg-blue-50"
        onClick={add}
      >
        + 添加
      </button>
    </div>
  )
}
