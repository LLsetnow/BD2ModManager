import { Channel, invoke } from '@tauri-apps/api/core'
import { readonly, ref } from 'vue'
import type { DownloadEvent } from './useUpdater'

export const GLURING_RELEASES_URL = 'https://github.com/LLsetnow/BD2GluRing/releases/latest'

const installed = ref(false)
const version = ref<string | null>(null)
const availableVersion = ref<string | null>(null)
const checking = ref(false)
const busy = ref(false)
const progress = ref<number | null>(null)
const downloadedBytes = ref(0)
const totalBytes = ref<number | null>(null)
const error = ref('')

async function refreshGluRing() {
    const [isInstalled, currentVersion] = await Promise.all([
        invoke<boolean>('is_gluring_installed'),
        invoke<string | null>('get_gluring_version'),
    ])
    installed.value = isInstalled
    version.value = isInstalled ? currentVersion : null
    if (!isInstalled || (version.value && availableVersion.value === version.value)) {
        availableVersion.value = null
    }
}

async function checkForGluRingUpdate() {
    if (busy.value || checking.value) return null
    checking.value = true
    error.value = ''
    try {
        const latest = await invoke<string | null>('check_for_gluring_update')
        availableVersion.value = latest
        return latest
    } catch (cause) {
        error.value = String(cause)
        return null
    } finally {
        checking.value = false
    }
}

async function installGluRing(automatic = false, expectedVersion?: string) {
    if (busy.value) return false
    busy.value = true
    error.value = ''
    progress.value = null
    downloadedBytes.value = 0
    totalBytes.value = null
    let total = 0
    let downloaded = 0
    const onEvent = new Channel<DownloadEvent>((event) => {
        if (event.event === 'Started') {
            total = event.data.totalSize ?? 0
            downloaded = 0
            totalBytes.value = event.data.totalSize
            downloadedBytes.value = 0
            progress.value = total ? 0 : null
        }
        if (event.event === 'Progress') {
            downloaded += event.data.chunkLength
            downloadedBytes.value = downloaded
            if (total) progress.value = Math.min(100, Math.floor(downloaded / total * 100))
        }
    })
    try {
        await invoke('download_gluring', { onEvent, automatic, expectedVersion })
        availableVersion.value = null
        await refreshGluRing()
        return true
    } catch (cause) {
        error.value = String(cause)
        return false
    } finally {
        busy.value = false
        totalBytes.value = null
        downloadedBytes.value = 0
    }
}

async function installGluRingFromFile(filePath: string) {
    if (busy.value) return false
    busy.value = true
    error.value = ''
    progress.value = null
    try {
        await invoke('install_gluring_from_file', { path: filePath })
        availableVersion.value = null
        await refreshGluRing()
        return true
    } catch (cause) {
        error.value = String(cause)
        return false
    } finally {
        busy.value = false
    }
}

async function uninstallGluRing() {
    if (busy.value) return false
    busy.value = true
    error.value = ''
    try {
        await invoke('uninstall_gluring')
        availableVersion.value = null
        await refreshGluRing()
        return true
    } catch (cause) {
        error.value = String(cause)
        return false
    } finally {
        busy.value = false
    }
}

async function launchGluRing() {
    await invoke('launch_gluring')
}

export function useGluRing() {
    return {
        installed: readonly(installed),
        version: readonly(version),
        availableVersion: readonly(availableVersion),
        checking: readonly(checking),
        busy: readonly(busy),
        progress: readonly(progress),
        downloadedBytes: readonly(downloadedBytes),
        totalBytes: readonly(totalBytes),
        error: readonly(error),
        refreshGluRing,
        checkForGluRingUpdate,
        installGluRing,
        installGluRingFromFile,
        uninstallGluRing,
        launchGluRing,
    }
}
