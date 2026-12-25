import { useEffect, useState } from 'react'
import * as api from '../../api/commands'
import type { EnvironmentRef, IpcError } from '../../api/types'
import Modal from '../common/Modal'
import Prompt from '../common/Prompt'
import { useEnvStore } from '../../stores/env'
import { useWorkspaceStore } from '../../stores/workspace'

interface EnvDocView {
  kind: string
  type: string
  version: number
  variables: Record<string, string>
}

/** 环境编辑器（LP2-18）：创建/重命名/删除/复制 + 变量表编辑。 */
export default function EnvManager(props: { onClose: () => void }) {
  const { snapshot, rescan } = useWorkspaceStore()
  const refreshVars = useEnvStore((s) => s.refresh)
  const activePath = useWorkspaceStore.getState().snapshot?.root
  const [selected, setSelected] = useState<string | null>(null)
  const [doc, setDoc] = useState<EnvDocView | null>(null)
  const [mtime, setMtime] = useState<number | undefined>(undefined)
  const [rows, setRows] = useState<[string, string][]>([])
  const [error, setError] = useState<string | null>(null)
  const [prompt, setPrompt] = useState<{
    kind: 'create' | 'rename' | 'copy' | 'delete'
    from?: string
  } | null>(null)
  const [dirty, setDirty] = useState(false)

  const envs: EnvironmentRef[] = snapshot?.environments ?? []

  // LP5-02：导出为 Postman 环境格式（保存为 .json，可被 Postman 导入）
  const exportSelected = async (name: string) => {
    const { save } = await import('@tauri-apps/plugin-dialog')
    const path = await save({ title: '导出 Postman 环境', defaultPath: `${name}.json` })
    if (!path) return
    const envPath = snapshot?.environments.find((e) => e.name === name)?.path
    if (!envPath) return
    const json = await api.exportPostmanEnvironment(envPath)
    await api.saveTextFile(path, json)
  }

  const load = async (name: string) => {
    setError(null)
    const ref = envs.find((e) => e.name === name)
    if (!ref) return
    try {
      const read = await api.readDocument(ref.path)
      const view = read.data as unknown as EnvDocView
      setDoc(view)
      setMtime(read.mtime)
      setRows(Object.entries(view.variables ?? {}))
      setSelected(name)
      setDirty(false)
    } catch (e) {
      setError((e as IpcError).message)
    }
  }

  useEffect(() => {
    if (!selected && envs.length > 0) {
      void load(envs[0].name)
    }
    // 首次打开自动选中第一个环境
  }, [envs.length]) // eslint-disable-line react-hooks/exhaustive-deps

  const save = async () => {
    if (!selected) return
    const ref = envs.find((e) => e.name === selected)
    if (!ref) return
    try {
      const variables = Object.fromEntries(rows)
      const newMtime = await api.writeDocument(
        ref.path,
        {
          kind: 'environment',
          type: doc?.type ?? 'environment',
          version: doc?.version ?? 1,
          variables,
        },
        mtime,
      )
      setMtime(newMtime)
      setDirty(false)
      setError(null)
      void refreshVars(activePath)
    } catch (e) {
      setError((e as IpcError).message)
    }
  }

  const doPromptAction = async (kind: string, from: string | undefined, name: string) => {
    try {
      if (kind === 'create') {
        await api.createEnvironment(name)
        await rescan()
        await load(name)
        setSelected(name)
      } else if (kind === 'rename' && from) {
        await api.renameEnvironment(from, name)
        setSelected(selected === from ? name : selected)
        await rescan()
      } else if (kind === 'copy' && from) {
        await api.copyEnvironment(from, name)
        await rescan()
      } else if (kind === 'delete' && from) {
        await api.deleteEnvironment(from)
        if (selected === from) {
          setSelected(null)
          setDoc(null)
          setRows([])
        }
        await rescan()
      }
      void refreshVars(activePath)
    } catch (e) {
      setError((e as IpcError).message)
    }
  }

  const updateRow = (index: number, patch: Partial<[string, string]>) => {
    setRows(rows.map((r, i) => (i === index ? ([patch[0] ?? r[0], patch[1] ?? r[1]] as [string, string]) : r)))
    setDirty(true)
  }

  return (
    <Modal title="环境管理" width="w-[680px]" onClose={props.onClose}>
      <div className="mb-3 flex flex-wrap items-center gap-1.5 text-xs">
        {envs.map((e) => (
          <button
            key={e.name}
            className={`rounded px-2 py-1 ${selected === e.name ? 'bg-blue-600 text-white' : 'bg-neutral-100 hover:bg-neutral-200'}`}
            onClick={() => void load(e.name)}
          >
            {e.name}
          </button>
        ))}
        <div className="ml-auto flex gap-1">
          <button className="rounded px-2 py-1 text-blue-600 hover:bg-blue-50" onClick={() => setPrompt({ kind: 'create' })}>
            新建
          </button>
          {selected && (
            <>
              <button className="rounded px-2 py-1 hover:bg-neutral-100" onClick={() => setPrompt({ kind: 'rename', from: selected })}>
                重命名
              </button>
              <button className="rounded px-2 py-1 hover:bg-neutral-100" onClick={() => setPrompt({ kind: 'copy', from: selected })}>
                复制
              </button>
              {/* LP5-02：导出为 Postman 环境格式 */}
              <button
                className="rounded px-2 py-1 hover:bg-neutral-100"
                title="导出为 Postman 环境格式（保存为 .json）"
                onClick={() => void exportSelected(selected)}
              >
                导出
              </button>
              <button className="rounded px-2 py-1 text-red-600 hover:bg-red-50" onClick={() => setPrompt({ kind: 'delete', from: selected })}>
                删除
              </button>
            </>
          )}
        </div>
      </div>

      {selected && doc ? (
        <>
          <table className="w-full text-xs">
            <thead>
              <tr className="border-b border-neutral-200 text-left text-neutral-400">
                <th className="w-56 py-1 font-normal">变量名</th>
                <th className="py-1 font-normal">值</th>
                <th className="w-8" />
              </tr>
            </thead>
            <tbody>
              {rows.map(([k, v], i) => (
                <tr key={i} className="border-b border-neutral-100">
                  <td className="py-0.5">
                    <input
                      className="w-full rounded border border-transparent px-1.5 py-1 font-mono outline-none hover:border-neutral-200 focus:border-blue-400"
                      value={k}
                      onChange={(e) => updateRow(i, [e.target.value, undefined])}
                    />
                  </td>
                  <td className="py-0.5">
                    <input
                      className="w-full rounded border border-transparent px-1.5 py-1 font-mono outline-none hover:border-neutral-200 focus:border-blue-400"
                      value={v}
                      onChange={(e) => updateRow(i, [undefined, e.target.value])}
                    />
                  </td>
                  <td>
                    <button
                      className="w-8 text-neutral-400 hover:text-red-600"
                      onClick={() => {
                        setRows(rows.filter((_, idx) => idx !== i))
                        setDirty(true)
                      }}
                    >
                      ×
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <div className="mt-2 flex items-center gap-2 text-xs">
            <button
              className="rounded px-2 py-1 text-blue-600 hover:bg-blue-50"
              onClick={() => {
                setRows([...rows, ['newVar', '']])
                setDirty(true)
              }}
            >
              + 添加变量
            </button>
            <span className="ml-auto flex items-center gap-2">
              {error && <span className="text-red-600">{error}</span>}
              <button
                className="rounded bg-blue-600 px-3 py-1 text-white hover:bg-blue-700"
                onClick={() => void save()}
              >
                {dirty ? '保存' : '已保存'}
              </button>
            </span>
          </div>
        </>
      ) : (
        <div className="py-6 text-center text-xs text-neutral-400">选择一个环境，或点“新建”</div>
      )}

      {prompt && (
        <Prompt
          title={
            prompt.kind === 'create'
              ? '新建环境'
              : prompt.kind === 'rename'
                ? '重命名环境'
                : prompt.kind === 'copy'
                  ? '复制环境为新名称'
                  : `删除环境“${prompt.from}”——输入环境名确认`
          }
          onOk={(name) => {
            void doPromptAction(prompt.kind, prompt.from, name)
            setPrompt(null)
          }}
          onCancel={() => setPrompt(null)}
        />
      )}
    </Modal>
  )
}
