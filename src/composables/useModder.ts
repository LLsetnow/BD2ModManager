import { Channel, invoke } from '@tauri-apps/api/core'
import { readonly, ref } from 'vue'
import type { DownloadEvent } from './useUpdater'

const installed = ref(false)
const version = ref<string | null>(null)
const availableVersion = ref<string | null>(null)
const checking = ref(false)
const busy = ref(false)
const progress = ref<number | null>(null)
const error = ref('')

async function refreshModder() {
    const [isInstalled, currentVersion] = await Promise.all([
        invoke<boolean>('is_modder_installed'),
        invoke<string | null>('get_modder_version'),
    ])
    installed.value = isInstalled
    version.value = isInstalled ? currentVersion : null
    if (!isInstalled || (version.value && availableVersion.value === version.value)) {
        availableVersion.value = null
    }
}

async function checkForModderUpdate() {
    if (busy.value || checking.value) return null
    checking.value = true
    error.value = ''
    try {
        const latest = await invoke<string | null>('check_for_modder_update')
        availableVersion.value = latest
        return latest
    } catch (cause) {
        error.value = String(cause)
        return null
    } finally {
        checking.value = false
    }
}

async function installModder(automatic = false, expectedVersion?: string) {
    if (busy.value) return
    busy.value = true
    error.value = ''
    progress.value = null
    let total = 0
    let downloaded = 0
    const onEvent = new Channel<DownloadEvent>((event) => {
        if (event.event === 'Started') {
            total = event.data.totalSize ?? 0
            downloaded = 0
            progress.value = total ? 0 : null
        }
        if (event.event === 'Progress') {
            downloaded += event.data.chunkLength
            if (total) progress.value = Math.min(100, Math.floor(downloaded / total * 100))
        }
    })
    try {
        await invoke('download_modder', { onEvent, automatic, expectedVersion })
        availableVersion.value = null
        await refreshModder()
    } catch (cause) {
        error.value = String(cause)
    } finally {
        busy.value = false
    }
}

export function useModder() {
    return {
        installed: readonly(installed),
        version: readonly(version),
        availableVersion: readonly(availableVersion),
        checking: readonly(checking),
        busy: readonly(busy),
        progress: readonly(progress),
        error: readonly(error),
        refreshModder,
        checkForModderUpdate,
        installModder,
    }
}
