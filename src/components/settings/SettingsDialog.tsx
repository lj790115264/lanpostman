import { useEffect, useState } from 'react'
import * as api from '../../api/commands'
import type { IpcError, Settings } from '../../api/types'
import Modal from '../common/Modal'
import { configureAutosave } from '../../stores/tabs'

/** 设置界面（LP2-21，技术文档 6.12 的设置项）。 */
export default function SettingsDialog(props: { onClose: () => void }) {
  const [settings, setSettings] = useState<Settings | null>(null)
  const [saved, setSaved] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    void api
      .getSettings()
      .then(setSettings)
      .catch((e) => setError((e as IpcError).message))
  }, [])

  const patch = (section: keyof Settings, values: Record<string, unknown>) => {
    if (!settings) return
    setSettings({
      ...settings,
      [section]: { ...(settings[section] as Record<string, unknown>), ...values },
    })
    setSaved(false)
  }

  const save = async () => {
    if (!settings) return
    try {
      await api.saveSettings(settings)
      configureAutosave(settings.editor.autosave, settings.editor.autosaveDelayMs)
      setSaved(true)
      setError(null)
    } catch (e) {
      setError((e as IpcError).message)
    }
  }

  if (!settings) {
    return (
      <Modal title="设置" onClose={props.onClose}>
        <div className="py-6 text-center text-xs text-neutral-400">{error ?? '加载中…'}</div>
      </Modal>
    )
  }

  const label = 'w-44 shrink-0 text-neutral-500'
  const input = 'rounded border border-neutral-300 px-2 py-1 font-mono text-xs outline-none focus:border-blue-500'
  const select = 'rounded border border-neutral-300 px-2 py-1 text-xs'

  return (
    <Modal title="设置" width="w-[560px]" onClose={props.onClose}>
      <div className="space-y-5 text-xs">
        <section>
          <h3 className="mb-2 font-medium">网络</h3>
          <div className="space-y-2">
            <label className="flex items-center gap-2">
              <span className={label}>请求超时（毫秒，0 不限）</span>
              <input
                type="number"
                min={0}
                className={input}
                value={settings.network.timeout}
                onChange={(e) => patch('network', { timeout: Number(e.target.value) })}
              />
            </label>
            <label className="flex items-center gap-2">
              <span className={label}>跟随重定向</span>
              <select
                className={select}
                value={settings.network.followRedirects ? 'yes' : 'no'}
                onChange={(e) => patch('network', { followRedirects: e.target.value === 'yes' })}
              >
                <option value="yes">是</option>
                <option value="no">否</option>
              </select>
            </label>
            <label className="flex items-center gap-2">
              <span className={label}>最大重定向次数</span>
              <input
                type="number"
                min={0}
                className={input}
                value={settings.network.maxRedirects}
                onChange={(e) => patch('network', { maxRedirects: Number(e.target.value) })}
              />
            </label>
            <label className="flex items-center gap-2">
              <span className={label}>SSL 证书校验</span>
              <select
                className={select}
                value={settings.network.sslVerify ? 'yes' : 'no'}
                onChange={(e) => patch('network', { sslVerify: e.target.value === 'yes' })}
              >
                <option value="yes">是</option>
                <option value="no">否（内网自签证书用）</option>
              </select>
            </label>
            <label className="flex items-center gap-2">
              <span className={label}>代理</span>
              <select
                className={select}
                value={settings.network.proxyMode}
                onChange={(e) =>
                  patch('network', { proxyMode: e.target.value as Settings['network']['proxyMode'] })
                }
              >
                <option value="system">跟随系统</option>
                <option value="none">不使用代理</option>
                <option value="custom">手动指定</option>
              </select>
              {settings.network.proxyMode === 'custom' && (
                <input
                  className={`${input} w-56`}
                  placeholder="http://proxy:8080"
                  value={settings.network.proxyUrl}
                  onChange={(e) => patch('network', { proxyUrl: e.target.value })}
                />
              )}
            </label>
            <label className="flex items-center gap-2">
              <span className={label}>响应体上限（字节）</span>
              <input
                type="number"
                min={0}
                className={input}
                value={settings.network.maxResponseBytes}
                onChange={(e) => patch('network', { maxResponseBytes: Number(e.target.value) })}
              />
            </label>
          </div>
        </section>

        <section>
          <h3 className="mb-2 font-medium">编辑</h3>
          <div className="space-y-2">
            <label className="flex items-center gap-2">
              <span className={label}>自动保存</span>
              <select
                className={select}
                value={settings.editor.autosave ? 'yes' : 'no'}
                onChange={(e) => patch('editor', { autosave: e.target.value === 'yes' })}
              >
                <option value="yes">是</option>
                <option value="no">否</option>
              </select>
            </label>
            <label className="flex items-center gap-2">
              <span className={label}>自动保存延迟（毫秒）</span>
              <input
                type="number"
                min={200}
                className={input}
                value={settings.editor.autosaveDelayMs}
                onChange={(e) => patch('editor', { autosaveDelayMs: Number(e.target.value) })}
              />
            </label>
          </div>
        </section>

        <section>
          <h3 className="mb-2 font-medium">历史</h3>
          <div className="space-y-2">
            <label className="flex items-center gap-2">
              <span className={label}>记录发送历史</span>
              <select
                className={select}
                value={settings.history.enabled ? 'yes' : 'no'}
                onChange={(e) => patch('history', { enabled: e.target.value === 'yes' })}
              >
                <option value="yes">是</option>
                <option value="no">否</option>
              </select>
            </label>
            <label className="flex items-center gap-2">
              <span className={label}>最多保留条数</span>
              <input
                type="number"
                min={0}
                className={input}
                value={settings.history.maxEntries}
                onChange={(e) => patch('history', { maxEntries: Number(e.target.value) })}
              />
            </label>
            <label className="flex items-center gap-2">
              <span className={label}>最多保留天数</span>
              <input
                type="number"
                min={0}
                className={input}
                value={settings.history.maxAgeDays}
                onChange={(e) => patch('history', { maxAgeDays: Number(e.target.value) })}
              />
            </label>
          </div>
        </section>

        <div className="flex items-center gap-2 border-t border-neutral-200 pt-3">
          {error && <span className="text-xs text-red-600">{error}</span>}
          <button
            className="ml-auto rounded bg-blue-600 px-4 py-1.5 text-xs text-white hover:bg-blue-700"
            onClick={() => void save()}
          >
            {saved ? '已保存' : '保存'}
          </button>
        </div>
      </div>
    </Modal>
  )
}
