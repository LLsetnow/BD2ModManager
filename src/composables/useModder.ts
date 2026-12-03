import { Channel, invoke } from '@tauri-apps/api/core'
import { readonly, ref } from 'vue'
import type { DownloadEvent } from './useUpdater'

const installed = ref(false)
const busy = ref(false)
const progress = ref<number | null>(null)
const error = ref('')

async function refreshModder() {
    installed.value = await invoke<boolean>('is_modder_installed')
}

async function installModder() {
    if (busy.value) return
    busy.value = true
    error.value = ''
    progress.value = null
    let total = 0
    let downloaded = 0
    const onEvent = new Channel<DownloadEvent>((event) => {
        if (event.event === 'Started') total = event.data.totalSize ?? 0
        if (event.event === 'Progress') {
            downloaded += event.data.chunkLength
            if (total) progress.value = Math.min(100, Math.floor(downloaded / total * 100))
        }
    })
    try {
        await invoke('download_modder', { onEvent })
        await refreshModder()
    } catch (cause) {
        error.value = String(cause)
    } finally {
        busy.value = false
    }
}

export function useModder() {
    return {
        installed: readonly(installed), busy: readonly(busy),
        progress: readonly(progress), error: readonly(error), refreshModder, installModder,
    }
}
