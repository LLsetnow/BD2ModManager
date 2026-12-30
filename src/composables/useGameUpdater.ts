import { computed, reactive, toRefs } from 'vue'
import { Channel, invoke } from '@tauri-apps/api/core'
import { useGameStore } from '../stores/game'
import { useLoggingStore } from '../stores/logging'
import { useSettingsStore } from '../stores/settings'

import { inferChannelFromPath, type GameChannel } from '../utils/gameChannel'

export type { GameChannel } from '../utils/gameChannel'
export type GameVoiceOption = 'auto' | 'jp' | 'kr' | 'all'

export interface GameClientStatus {
  channel: GameChannel
  gameRoot: string
  installedVersion: string
  installedBuild: string
  officialBuild: string
  updateAvailable: boolean
  packageSizeBytes: number
}

export interface GameResourcesStatus {
  catalogVersion: string | null
  voice: string | null
  cacheDir: string
  totalBundles: number
  cachedBundles: number
  missingBundles: number
  missingBytes: number
  needsGameRefresh: boolean
  message: string | null
}

export interface GameUpdateCheckResult {
  client: GameClientStatus
  resources: GameResourcesStatus | null
  resourcesError: string | null
}

export interface GameClientUpdateResult {
  channel: GameChannel
  gameRoot: string
  previousVersion: string
  previousBuild: string
  targetVersion: string
  targetBuild: string
  changedFiles: number
  addedFiles: number
  removedFiles: number
  applied: boolean
  alreadyLatest: boolean
  cachePath: string | null
  backupPath: string | null
}

export interface GameResourcesUpdateResult {
  catalogVersion: string
  voice: string
  cacheDir: string
  totalBundles: number
  downloadedBundles: number
  downloadedBytes: number
}

export type GameUpdateEvent =
  | {
      event: 'Stage'
      data: {
        stage: string
        message: string
      }
    }
  | {
      event: 'ClientDownloadProgress'
      data: {
        downloadedBytes: number
        totalBytes: number
        speedBytesPerSec: number
      }
    }
  | {
      event: 'ClientDiffPreview'
      data: {
        targetVersion: string
        changedFiles: number
        addedFiles: number
        removedFiles: number
      }
    }
  | {
      event: 'ResourcesProgress'
      data: {
        completedBundles: number
        totalBundles: number
        failedBundles: number
        downloadedBytes: number
        totalBytes: number
        speedBytesPerSec: number
      }
    }
  | {
      event: 'Log'
      data: {
        message: string
      }
    }

export type GameUpdaterStage =
  | 'idle'
  | 'checking'
  | 'downloadingClient'
  | 'verifyingClient'
  | 'applyingClient'
  | 'downloadingResources'
  | 'verifyingResources'
  | 'cancelling'

export interface GameUpdaterProgress {
  downloadedBytes: number
  totalBytes: number
  speedBytesPerSec: number
  completedBundles: number
  totalBundles: number
  failedBundles: number
}

const state = reactive({
  channel: 'pc' as GameChannel,
  voice: 'auto' as GameVoiceOption,
  jobs: '12',
  stage: 'idle' as GameUpdaterStage,
  stageMessage: '',
  checkResult: null as GameUpdateCheckResult | null,
  lastClientResult: null as GameClientUpdateResult | null,
  lastResourcesResult: null as GameResourcesUpdateResult | null,
  error: null as string | null,
  progress: {
    downloadedBytes: 0,
    totalBytes: 0,
    speedBytesPerSec: 0,
    completedBundles: 0,
    totalBundles: 0,
    failedBundles: 0,
  } as GameUpdaterProgress,
})

function resetProgress() {
  state.progress.downloadedBytes = 0
  state.progress.totalBytes = 0
  state.progress.speedBytesPerSec = 0
  state.progress.completedBundles = 0
  state.progress.totalBundles = 0
  state.progress.failedBundles = 0
}

function handleEvent(event: GameUpdateEvent) {
  switch (event.event) {
    case 'Stage': {
      const stage = event.data.stage as GameUpdaterStage
      state.stage = stage
      state.stageMessage = event.data.message
      break
    }
    case 'ClientDownloadProgress': {
      state.stage = 'downloadingClient'
      state.progress.downloadedBytes = event.data.downloadedBytes
      state.progress.totalBytes = event.data.totalBytes
      state.progress.speedBytesPerSec = event.data.speedBytesPerSec
      break
    }
    case 'ClientDiffPreview': {
      state.stage = 'verifyingClient'
      break
    }
    case 'ResourcesProgress': {
      state.stage = 'downloadingResources'
      state.progress.completedBundles = event.data.completedBundles
      state.progress.totalBundles = event.data.totalBundles
      state.progress.failedBundles = event.data.failedBundles
      state.progress.downloadedBytes = event.data.downloadedBytes
      state.progress.totalBytes = event.data.totalBytes
      state.progress.speedBytesPerSec = event.data.speedBytesPerSec
      break
    }
    case 'Log': {
      state.stageMessage = event.data.message
      break
    }
  }
}

let selectionRevision = 0
let channelPinnedByUser = false
let lastObservedGameDir: string | null | undefined


export function formatGameUpdaterError(
  raw: string,
  t: (key: string, params?: Record<string, unknown>) => string,
): string {
  const base = 'settingsTab.updates.gameUpdater.errors.'
  let match = raw.match(/^Missing BrownDust2 registry entry for channel (\S+) \((\d+)\)$/)
  if (match) return t(base + 'missingRegistry', { channel: match[1], ssn: match[2] })

  match = raw.match(/^Missing installation directory for channel (\S+) \((\d+)\) at (.+)$/)
  if (match) return t(base + 'missingDirectory', { channel: match[1], ssn: match[2], path: match[3] })

  match = raw.match(/^Incomplete installation \(missing (.+?)\) at (.+)$/)
  if (match) return t(base + 'incompleteInstallation', { file: match[1], path: match[2] })

  match = raw.match(/^Installation directory or registry channel mismatch: (.+)$/)
  if (match) return t(base + 'channelMismatch', { path: match[1] })

  match = raw.match(/^Channel service mismatch in launcher\.settings: expected (.+), got (.+)$/)
  if (match) return t(base + 'serviceMismatch', { expected: match[1], actual: match[2] })

  match = raw.match(/^Version package mismatch in (.+?): expected only (.+)$/)
  if (match) return t(base + 'packageMismatch', { path: match[1], expected: match[2] })

  match = raw.match(/^Close the game and launcher first: (.+)$/)
  if (match) return t(base + 'closeGameFirst', { processes: match[1] })

  return raw
}

export function useGameUpdater() {
  const gameStore = useGameStore()
  const loggingStore = useLoggingStore()
  const settingsStore = useSettingsStore()

  function syncChannelFromSettings() {
    const currentDir = settingsStore.settings.gameDirectory ?? null
    if (lastObservedGameDir === undefined) {
      lastObservedGameDir = currentDir
      if (!channelPinnedByUser) {
        state.channel = inferChannelFromPath(currentDir)
      }
      return
    }
    if (lastObservedGameDir !== currentDir) {
      lastObservedGameDir = currentDir
      ++selectionRevision
      channelPinnedByUser = false
      state.channel = inferChannelFromPath(currentDir)
      state.checkResult = null
      state.error = null
    }
  }

  function setChannel(channel: GameChannel) {
    ++selectionRevision
    channelPinnedByUser = true
    state.channel = channel
    state.checkResult = null
    state.error = null
  }

  const isBusy = computed(() => state.stage !== 'idle')
  const isDownloading = computed(
    () =>
      state.stage === 'downloadingClient'
      || state.stage === 'downloadingResources',
  )
  const hasPendingGameUpdate = computed(() => {
    const clientPending = Boolean(state.checkResult?.client.updateAvailable)
    const resourcesPending = Boolean(
      state.checkResult?.resources
        && !state.checkResult.resources.needsGameRefresh
        && state.checkResult.resources.missingBundles > 0,
    )
    return clientPending || resourcesPending
  })

  async function checkForGameUpdate(includeResources = true) {
    if (isBusy.value) return null
    syncChannelFromSettings()
    const revision = selectionRevision
    const voice = state.voice
    const stillCurrent = () => {
      syncChannelFromSettings()
      return revision === selectionRevision && state.voice === voice
    }
    state.stage = 'checking'
    state.error = null
    state.checkResult = null
    try {
      const result = await invoke<GameUpdateCheckResult>('check_game_update', {
        channel: channelPinnedByUser ? state.channel : null,
        includeResources,
        voice: state.voice === 'auto' ? null : state.voice,
      })
      if (!stillCurrent()) return null
      state.channel = result.client.channel
      state.checkResult = result
      return result
    } catch (error) {
      if (!stillCurrent()) return null
      const msg = error instanceof Error ? error.message : String(error)
      state.error = msg
      loggingStore.logError('Failed to check game update:', error)
      return null
    } finally {
      state.stage = 'idle'
      state.stageMessage = ''
    }
  }

  async function runClientUpdate(apply = true) {
    if (isBusy.value) return null
    syncChannelFromSettings()
    if (state.checkResult?.client.channel !== state.channel) {
      await checkForGameUpdate(true)
      return null
    }
    state.stage = 'checking'
    state.error = null
    state.lastClientResult = null
    resetProgress()

    const channel = new Channel<GameUpdateEvent>()
    channel.onmessage = handleEvent

    try {
      const result = await invoke<GameClientUpdateResult>('run_game_client_update', {
        channel: state.channel,
        apply,
        onEvent: channel,
      })
      state.lastClientResult = result
      if (result.applied) {
        await gameStore.refresh()
      }
      state.stage = 'idle'
      state.stageMessage = ''
      await checkForGameUpdate(true)
      return result
    } catch (error) {
      const msg = error instanceof Error ? error.message : String(error)
      state.error = msg
      loggingStore.logError('Failed to update game client:', error)
      return null
    } finally {
      state.stage = 'idle'
      state.stageMessage = ''
    }
  }

  async function runResourcesUpdate() {
    if (isBusy.value) return null
    syncChannelFromSettings()
    if (state.checkResult?.client.channel !== state.channel) {
      await checkForGameUpdate(true)
      return null
    }
    state.stage = 'checking'
    state.error = null
    state.lastResourcesResult = null
    resetProgress()

    const channel = new Channel<GameUpdateEvent>()
    channel.onmessage = handleEvent

    try {
      const parsedJobs = Number.parseInt(state.jobs, 10)
      const result = await invoke<GameResourcesUpdateResult>('run_game_resources_update', {
        channel: state.channel,
        voice: state.voice === 'auto' ? null : state.voice,
        jobs: Number.isFinite(parsedJobs) ? parsedJobs : 12,
        onEvent: channel,
      })
      state.lastResourcesResult = result
      state.stage = 'idle'
      state.stageMessage = ''
      await checkForGameUpdate(true)
      return result
    } catch (error) {
      const msg = error instanceof Error ? error.message : String(error)
      state.error = msg
      loggingStore.logError('Failed to update game resources:', error)
      return null
    } finally {
      state.stage = 'idle'
      state.stageMessage = ''
    }
  }

  async function cancelGameUpdate() {
    if (!isBusy.value) return
    state.stage = 'cancelling'
    try {
      await invoke('cancel_game_update')
    } catch (error) {
      loggingStore.logError('Failed to cancel game update:', error)
    }
  }

  return {
    ...toRefs(state),
    isBusy,
    isDownloading,
    hasPendingGameUpdate,
    setChannel,
    checkForGameUpdate,
    runClientUpdate,
    runResourcesUpdate,
    cancelGameUpdate,
  }
}
