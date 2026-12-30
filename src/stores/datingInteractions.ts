import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { useGameStore } from './game'
import { i18n } from '../i18n'
import { useSettingsStore } from './settings'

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
  const preferences = useSettingsStore()
  let saveQueue: Promise<void> = Promise.resolve()
  let saveRevision = 0
  let loadRevision = 0
  let directoryRevision = 0

  watch(() => preferences.settings.gameDirectory, () => {
    ++directoryRevision
    ++loadRevision
    ++saveRevision
    settings.value = undefined
    status.value = undefined
    message.value = ''
    error.value = ''
  }, { flush: 'sync' })

  watch(() => gameStore.bundledPluginUpdates, plugins => {
    if (plugins && status.value) Object.assign(status.value, plugins.dating)
  })

  async function load() {
    const request = ++loadRevision
    await saveQueue
    if (request !== loadRevision) return
    const result = await invoke<DatingStatus>('get_local_interactions')
    if (request !== loadRevision) return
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
    const directory = directoryRevision
    const expectedSettingsPath = status.value?.settingsPath
    const revision = ++saveRevision
    ++loadRevision
    const payload = JSON.parse(JSON.stringify(settings.value)) as DatingSettings
    error.value = ''
    const operation = saveQueue.then(() => {
      if (directory === directoryRevision) {
        return invoke<void>('save_local_interactions', { settings: payload, expectedSettingsPath })
      }
    })
    saveQueue = operation.then(() => undefined, () => undefined)
    return operation.then(() => {
      if (status.value && revision === saveRevision) {
        status.value.settings = structuredClone(payload)
      }
    }).catch(cause => {
      if (revision !== saveRevision) return
      error.value = cause === 'GameDirectoryChanged'
        ? i18n.global.t('modLoaderTab.errors.directoryChanged')
        : String(cause)
      return load().catch(() => {
        if (status.value && revision === saveRevision) {
          settings.value = JSON.parse(JSON.stringify(status.value.settings))
        }
      })
    })
  }
  async function flushSaves() { await saveQueue }
  return { status, settings, busy, message, error, load, ensureLoaded, run, save, flushSaves }
})
