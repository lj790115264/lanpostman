import { create } from 'zustand'
import * as api from '../api/commands'
import type { ConsoleEntry, RunResult, RunInput, VarWrite } from '../api/types'

export interface RunState {
  running: boolean
  runId?: number
  result?: RunResult
  /** 响应体字节（解压后；由 get_response_body 取回）。 */
  body?: Uint8Array
  /** 解码后的响应体文本（非二进制时）。 */
  bodyText?: string
  receivedBytes: number
  /** 脚本控制台（LP4-09）：执行期间由 run://event 实时填充。 */
  console: ConsoleEntry[]
  /** 脚本写入的变量（LP4-09）。 */
  varWrites?: VarWrite[]
}

interface RunStore {
  /** 每个标签页最近一次发送（技术文档 6.5 注册表的镜像）。 */
  runs: Record<string, RunState>

  send: (tabId: string, input: RunInput) => Promise<void>
  cancel: (tabId: string) => void
  onProgress: (runId: number, receivedBytes: number) => void
  onConsole: (runId: number, entry: ConsoleEntry) => void
  onDone: (runId: number, result: RunResult) => Promise<void>
  clearConsole: (tabId: string) => void
  clear: (tabId: string) => void
}

/** runId → tabId，用于事件回派。 */
const runToTab = new Map<number, string>()

export const useRunStore = create<RunStore>()((set, get) => ({
  runs: {},

  send: async (tabId, input: RunInput) => {
    const current = get().runs[tabId]
    if (current?.running) return
    const runId = await api.startRun(input)
    runToTab.set(runId, tabId)
    set((s) => ({
      runs: {
        ...s.runs,
        [tabId]: { running: true, runId, receivedBytes: 0, console: [] },
      },
    }))
  },

  cancel: (tabId) => {
    const run = get().runs[tabId]
    if (run?.runId) {
      void api.cancelRun(run.runId)
    }
  },

  onProgress: (runId, receivedBytes) => {
    const tabId = runToTab.get(runId)
    if (!tabId) return
    set((s) => {
      const run = s.runs[tabId]
      if (!run || run.runId !== runId) return s
      return { runs: { ...s.runs, [tabId]: { ...run, receivedBytes } } }
    })
  },

  // 实时控制台（LP4-09）：事件到达即追加；done 后用结果里的全量清单覆盖
  onConsole: (runId, entry) => {
    const tabId = runToTab.get(runId)
    if (!tabId) return
    set((s) => {
      const run = s.runs[tabId]
      if (!run || run.runId !== runId) return s
      const console = [...run.console, entry].slice(-1000)
      return { runs: { ...s.runs, [tabId]: { ...run, console } } }
    })
  },

  onDone: async (runId, result) => {
    const tabId = runToTab.get(runId)
    if (!tabId) return
    runToTab.delete(runId)
    // 取响应体字节（技术文档 6.5：响应体与结果分开取）
    let body: Uint8Array | undefined
    let bodyText: string | undefined
    if (result.response && !result.response.isBinary) {
      try {
        const bytes = await api.getResponseBody(runId)
        body = new Uint8Array(bytes)
        bodyText = decodeBody(body, result.response.contentType)
      } catch {
        // 结果已有，响应体取不到时界面显示错误即可
      }
    } else if (result.response) {
      try {
        body = new Uint8Array(await api.getResponseBody(runId))
      } catch {
        // 同上
      }
    }
    set((s) => {
      const run = s.runs[tabId]
      if (!run || run.runId !== runId) return s
      return {
        runs: {
          ...s.runs,
          [tabId]: {
            running: false,
            runId,
            result,
            body,
            bodyText,
            receivedBytes: result.response?.bodyBytes ?? 0,
            console: result.console,
            varWrites: result.varWrites,
          },
        },
      }
    })
  },

  clearConsole: (tabId) => {
    set((s) => {
      const run = s.runs[tabId]
      if (!run) return s
      return { runs: { ...s.runs, [tabId]: { ...run, console: [] } } }
    })
  },

  clear: (tabId) => {
    set((s) => {
      const runs = { ...s.runs }
      delete runs[tabId]
      return { runs }
    })
  },
}))

/** 按响应的 charset 解码；失败退回 UTF-8（技术文档 6.4 的前端侧镜像）。 */
function decodeBody(bytes: Uint8Array, contentType?: string): string {
  const label = contentType
    ?.split(';')
    .map((p) => p.trim())
    .find((p) => p.toLowerCase().startsWith('charset='))
    ?.slice('charset='.length)
    .replace(/"/g, '')
  try {
    return new TextDecoder(label || 'utf-8').decode(bytes)
  } catch {
    return new TextDecoder('utf-8').decode(bytes)
  }
}
