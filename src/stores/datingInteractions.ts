import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { useGameStore } from './game'

export type DatingScene = { sceneId: string; costumeId: number; avatarAddress: string; title: string; enabled: boolean; nativeEnabled: boolean; useMods: boolean }
export type DatingSettings = { schemaVersion: number; enabled: boolean; pEntriesEnabled: boolean; nativeEntriesEnabled: boolean; dragHoldSeconds: number; markerOpacity: number; scenes: DatingScene[] }
export type DatingStatus = { settings: DatingSettings; installed: boolean; pluginCurrent: boolean; pluginVersion: string; settingsPath: string }

// Keep the draft across page changes and preserve legacy fields when saving.
export const useDatingInteractionsStore = defineStore('datingInteractions', () => {
  const status = ref<DatingStatus>()
  const settings = ref<DatingSettings>()
  const busy = ref(false)
  const message = ref('')
  const error = ref('')
  const gameStore = useGameStore()
  let saveQueue: Promise<void> = Promise.resolve()
  let saveRevision = 0

  watch(() => gameStore.bundledPluginUpdates, plugins => {
    if (plugins && status.value) Object.assign(status.value, plugins.dating)
  })

  async function load() {
    await saveQueue
    const result = await invoke<DatingStatus>('get_local_interactions')
    status.value = result
    settings.value = structuredClone(result.settings)
  }
  async function ensureLoaded() { if (!settings.value) await load() }
  async function run(action: () => Promise<void>) {
    if (busy.value) return
    busy.value = true; error.value = ''; message.value = ''
    try { await action() } catch (cause) { error.value = String(cause) } finally { busy.value = false }
  }
  function save() {
    if (!settings.value) return Promise.resolve()
    const revision = ++saveRevision
    const payload = JSON.parse(JSON.stringify(settings.value)) as DatingSettings
    error.value = ''
    const operation = saveQueue.then(() => invoke('save_local_interactions', { settings: payload }))
    saveQueue = operation.then(() => undefined, () => undefined)
    return operation.then(() => {
      if (status.value && revision === saveRevision) {
        status.value.settings = structuredClone(payload)
      }
    }).catch(cause => {
      error.value = String(cause)
      if (revision === saveRevision) {
        return load().catch(() => {
          if (status.value) settings.value = structuredClone(status.value.settings)
        })
      }
    })
  }
  async function flushSaves() { await saveQueue }
  return { status, settings, busy, message, error, load, ensureLoaded, run, save, flushSaves }
})
