import type { AssertOp, AssertRule, AssertTarget, ExtractRule, ExtractScope } from '../../api/types'

/**
 * 提取规则与断言规则的编辑表单（LP4-10）。
 *
 * 表单写出的对象与技术文档 5.2 一致：ExtractRule { jsonPath, variable,
 * scope, overwrite? }（overwrite 默认 true，只有 false 时才写字段）；
 * AssertRule { target, op, value, jsonPath?, header?, name? }。
 * 每个 target 只显示允许的操作符与对应字段（与 rules.rs 的执行语义对应）。
 */

const EXTRACT_SCOPES: ExtractScope[] = ['environment', 'collection', 'global']

export function ExtractPanel(props: {
  rules: ExtractRule[]
  onChange: (rules: ExtractRule[]) => void
}) {
  const { rules, onChange } = props

  const update = (index: number, patch: Partial<ExtractRule>) => {
    onChange(rules.map((r, i) => (i === index ? { ...r, ...patch } : r)))
  }

  return (
    <div className="text-xs">
      <p className="px-1.5 pb-1 pt-2 text-[11px] text-neutral-400">
        响应为 JSON 时执行；命中的第一个值存入变量（覆盖层，不写文件）。
        JSONPath 需以 $ 开头。
      </p>
      <div className="flex items-center gap-2 border-b border-neutral-200 px-1.5 py-1 text-[11px] text-neutral-400">
        <span className="flex-1">JSONPath</span>
        <span className="w-40">变量名</span>
        <span className="w-28">作用域</span>
        <span className="w-16 text-center">覆盖已有</span>
        <span className="w-6" />
      </div>
      {rules.map((rule, i) => {
        const badPath = rule.jsonPath.trim() !== '' && !rule.jsonPath.trim().startsWith('$')
        return (
          <div key={i} className="flex items-center gap-2 border-b border-neutral-100 px-1.5 py-1">
            <input
              className={`min-w-0 flex-1 rounded border px-1.5 py-1 font-mono outline-none focus:border-blue-400 ${
                badPath ? 'border-red-400' : 'border-transparent hover:border-neutral-200'
              }`}
              placeholder="$.data.id"
              value={rule.jsonPath}
              onChange={(e) => update(i, { jsonPath: e.target.value })}
            />
            <input
              className="w-40 rounded border border-transparent px-1.5 py-1 font-mono outline-none hover:border-neutral-200 focus:border-blue-400"
              placeholder="变量名"
              value={rule.variable}
              onChange={(e) => update(i, { variable: e.target.value })}
            />
            <select
              className="w-28 rounded border border-neutral-200 px-1 py-1"
              value={rule.scope}
              onChange={(e) => update(i, { scope: e.target.value as ExtractScope })}
            >
              {EXTRACT_SCOPES.map((s) => (
                <option key={s} value={s}>
                  {s}
                </option>
              ))}
            </select>
            <input
              type="checkbox"
              className="w-16 accent-blue-600"
              checked={rule.overwrite !== false}
              onChange={(e) => update(i, { overwrite: e.target.checked ? undefined : false })}
            />
            <button
              className="w-6 rounded text-neutral-400 hover:bg-red-50 hover:text-red-600"
              title="删除"
              onClick={() => onChange(rules.filter((_, idx) => idx !== i))}
            >
              ×
            </button>
          </div>
        )
      })}
      <button
        className="px-1.5 py-1.5 text-[11px] text-blue-600 hover:bg-blue-50"
        onClick={() => onChange([...rules, { jsonPath: '', variable: '', scope: 'environment' }])}
      >
        + 添加提取规则
      </button>
    </div>
  )
}

/** 每个 target 允许的操作符（技术文档 6.7，与 rules.rs 的执行语义一致）。 */
const OPS_BY_TARGET: Record<AssertTarget, AssertOp[]> = {
  status: ['eq', 'neq', 'lt', 'lte', 'gt', 'gte'],
  header: ['exists', 'notExists', 'eq', 'neq', 'contains', 'notContains', 'matches'],
  body: [
    'eq',
    'neq',
    'lt',
    'lte',
    'gt',
    'gte',
    'exists',
    'notExists',
    'contains',
    'notContains',
    'matches',
    'type',
  ],
  time: ['lt', 'lte', 'gt', 'gte', 'eq'],
}

const TARGETS: AssertTarget[] = ['status', 'header', 'body', 'time']

/** exists/notExists 只判断存在性，不需要期望值。 */
const VALUELESS_OPS: AssertOp[] = ['exists', 'notExists']

export function AssertPanel(props: {
  rules: AssertRule[]
  onChange: (rules: AssertRule[]) => void
}) {
  const { rules, onChange } = props

  const update = (index: number, patch: Partial<AssertRule>) => {
    onChange(rules.map((r, i) => (i === index ? { ...r, ...patch } : r)))
  }

  // 切 target 时：操作符换成该 target 的第一个；清掉不适用的字段
  const setTarget = (index: number, target: AssertTarget) => {
    const ops = OPS_BY_TARGET[target]
    const opsChanged = !ops.includes(rules[index].op)
    update(index, {
      target,
      op: opsChanged ? ops[0] : rules[index].op,
      ...(target === 'body' ? {} : { jsonPath: undefined }),
      ...(target === 'header' ? {} : { header: undefined }),
    })
  }

  return (
    <div className="text-xs">
      <p className="px-1.5 pb-1 pt-2 text-[11px] text-neutral-400">
        无代码断言：发送后执行，结果在响应区“断言结果”。期望值支持 {'{{变量}}'}；
        失败不影响请求结果。
      </p>
      {rules.map((rule, i) => {
        const needValue = !VALUELESS_OPS.includes(rule.op)
        const badPath =
          rule.target === 'body' && (rule.jsonPath ?? '').trim() !== '' && !(rule.jsonPath ?? '').trim().startsWith('$')
        return (
          <div key={i} className="border-b border-neutral-100 px-1.5 py-1">
            <div className="flex flex-wrap items-center gap-2">
              <select
                className="w-20 rounded border border-neutral-200 px-1 py-1"
                value={rule.target}
                onChange={(e) => setTarget(i, e.target.value as AssertTarget)}
              >
                {TARGETS.map((t) => (
                  <option key={t} value={t}>
                    {t}
                  </option>
                ))}
              </select>
              <select
                className="w-28 rounded border border-neutral-200 px-1 py-1"
                value={rule.op}
                onChange={(e) => update(i, { op: e.target.value as AssertOp })}
              >
                {OPS_BY_TARGET[rule.target].map((op) => (
                  <option key={op} value={op}>
                    {op}
                  </option>
                ))}
              </select>
              {rule.target === 'header' && (
                <input
                  className="w-44 rounded border border-transparent px-1.5 py-1 font-mono outline-none hover:border-neutral-200 focus:border-blue-400"
                  placeholder="响应头名"
                  value={rule.header ?? ''}
                  onChange={(e) => update(i, { header: e.target.value })}
                />
              )}
              {rule.target === 'body' && (
                <input
                  className={`w-56 rounded border px-1.5 py-1 font-mono outline-none focus:border-blue-400 ${
                    badPath ? 'border-red-400' : 'border-transparent hover:border-neutral-200'
                  }`}
                  placeholder="$.data.id"
                  value={rule.jsonPath ?? ''}
                  onChange={(e) => update(i, { jsonPath: e.target.value })}
                />
              )}
              {needValue && (
                <input
                  className="w-40 rounded border border-transparent px-1.5 py-1 font-mono outline-none hover:border-neutral-200 focus:border-blue-400"
                  placeholder="期望值"
                  value={rule.value}
                  onChange={(e) => update(i, { value: e.target.value })}
                />
              )}
              <input
                className="min-w-0 flex-1 rounded border border-transparent px-1.5 py-1 outline-none hover:border-neutral-200 focus:border-blue-400"
                placeholder="名称（可选）"
                value={rule.name ?? ''}
                onChange={(e) => update(i, { name: e.target.value || undefined })}
              />
              <button
                className="w-6 rounded text-neutral-400 hover:bg-red-50 hover:text-red-600"
                title="删除"
                onClick={() => onChange(rules.filter((_, idx) => idx !== i))}
              >
                ×
              </button>
            </div>
          </div>
        )
      })}
      <button
        className="px-1.5 py-1.5 text-[11px] text-blue-600 hover:bg-blue-50"
        onClick={() => onChange([...rules, { target: 'status', op: 'eq', value: '200' }])}
      >
        + 添加断言
      </button>
    </div>
  )
}

/** 断言规则的一行描述（结果面板里没有名称时用）。 */
export function describeAssertRule(rule: AssertRule): string {
  if (rule.name) return rule.name
  switch (rule.target) {
    case 'status':
      return `状态码 ${rule.op} ${rule.value}`
    case 'header':
      return `响应头 ${rule.header ?? '?'} ${rule.op}${VALUELESS_OPS.includes(rule.op) ? '' : ` ${rule.value}`}`
    case 'body':
      return `${rule.jsonPath ?? '?'} ${rule.op}${VALUELESS_OPS.includes(rule.op) ? '' : ` ${rule.value}`}`
    case 'time':
      return `耗时 ${rule.op} ${rule.value}ms`
  }
}
