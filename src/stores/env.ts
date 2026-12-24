import { create } from 'zustand'
import * as api from '../api/commands'
import type { EffectiveVariables } from '../api/types'

interface EnvStore {
  /** 三个作用域合并后的有效变量（每个键带来源标记）。 */
  variables: EffectiveVariables
  loading: boolean
  refresh: (requestPath?: string) => Promise<void>
}

export const useEnvStore = create<EnvStore>()((set) => ({
  variables: {},
  loading: false,

  refresh: async (requestPath) => {
    set({ loading: true })
    try {
      const variables = await api.getEffectiveVariables(requestPath)
      set({ variables, loading: false })
    } catch {
      // 没打开工作区或环境文件损坏时保持旧值
      set({ loading: false })
    }
  },
}))
