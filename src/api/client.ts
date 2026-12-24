import { invoke as tauriInvoke } from '@tauri-apps/api/core'
import { listen as tauriListen } from '@tauri-apps/api/event'
import type { IpcError } from './types'

export type { IpcError }

function isIpcError(value: unknown): value is IpcError {
  return typeof value === 'object' && value !== null && 'code' in value && 'message' in value
}

/** 把后端返回值或异常统一成 IpcError（技术文档 7.4）。 */
export function normalizeError(raw: unknown): IpcError {
  if (isIpcError(raw)) return raw
  if (raw instanceof Error) return { code: 'INTERNAL', message: raw.message }
  return { code: 'INTERNAL', message: String(raw) }
}

export async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await tauriInvoke<T>(cmd, args)
  } catch (raw) {
    throw normalizeError(raw)
  }
}

export async function listen<T>(event: string, handler: (payload: T) => void) {
  return tauriListen<T>(event, (e) => handler(e.payload))
}
