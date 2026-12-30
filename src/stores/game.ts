import { defineStore } from "pinia";
import { onScopeDispose, readonly, ref, watch } from "vue";
import { useSettingsStore } from "./settings";
import { invoke } from "@tauri-apps/api/core";
import { useLoggingStore } from "./logging";
import { useNotificationStore } from "./notification";

// #[derive(Serialize)]
// #[serde(tag = "type", content = "reason")]
// pub enum CanRemove {
//     Yes,
//     No(String),
// }

type CanRemove = { type: "Yes" } | { type: "No"; reason: string }

interface VersionInfo {
    status: "Installed" | "InstalledButOutdated" | "NotInstalled",
    version: string,
    canRemove: CanRemove,
    canConfigure: boolean
}

export type BundledGamePluginStatus = { installed: boolean; pluginCurrent: boolean; pluginVersion: string; availableVersion: string | null }
export type BundledGamePlugins = { dating: BundledGamePluginStatus; skins: BundledGamePluginStatus }
type BundledPluginSync = { changed: boolean; gameRunning: boolean; errors: string[] }

export const useGameStore = defineStore("game", () => {
    const loggingStore = useLoggingStore()
    const notificationStore = useNotificationStore()

    const settingsStore = useSettingsStore()

    const gameVersion = ref<string | null>(null)
    const bepinexVersion = ref<VersionInfo | null>(null)
    const browndustxVersion = ref<VersionInfo | null>(null)
    const configurationManagerVersion = ref<VersionInfo | null>(null)

    const isGameRunning = ref<boolean>(false)
    const bundledPluginUpdates = ref<BundledGamePlugins | null>(null)
    const modPreviewVersion = ref<string | null>(null)
    const modPreviewInstalled = ref(false)
    let pluginStatusRequest = 0
    let versionRequest = 0
    let retryPluginSync: ReturnType<typeof setTimeout> | undefined
    let periodicPluginSync: ReturnType<typeof setInterval> | undefined
    let syncRequest = 0

    async function refreshPluginStatuses() {
        const request = ++pluginStatusRequest
        const [plugins, preview, previewInstalled] = await Promise.allSettled([
            invoke<BundledGamePlugins>('get_bundled_game_plugins'),
            invoke<string | null>('get_mod_preview_version'),
            invoke<boolean>('is_mod_preview_installed'),
        ])
        if (request !== pluginStatusRequest) return
        if (plugins.status === 'fulfilled') bundledPluginUpdates.value = plugins.value
        else loggingStore.logError('Could not read game plugins:', plugins.reason)
        if (preview.status === 'fulfilled') modPreviewVersion.value = preview.value
        else loggingStore.logError('Could not read ModPreview version:', preview.reason)
        if (previewInstalled.status === 'fulfilled') modPreviewInstalled.value = previewInstalled.value
        else loggingStore.logError('Could not read ModPreview installation status:', previewInstalled.reason)
    }

    async function syncBundledPlugins() {
        clearTimeout(retryPluginSync)
        const request = ++syncRequest
        const gameDirectory = settingsStore.settings.gameDirectory
        if (!gameDirectory) return

        try {
            const result = await invoke<BundledPluginSync>('sync_bundled_game_plugins', { gameDirectory })
            if (request !== syncRequest || settingsStore.settings.gameDirectory !== gameDirectory || !result) return

            isGameRunning.value = result.gameRunning
            if (result.gameRunning) {
                retryPluginSync = setTimeout(() => void syncBundledPlugins(), 15_000)
            }
            if (result.errors.length) {
                loggingStore.logError('Could not update all bundled game plugins:', result.errors)
                notificationStore.add({ type: 'warn', message: result.errors.join('\n') })
            }
            if (result.changed) await refresh()
            await refreshPluginStatuses()
        } catch (error) {
            loggingStore.logError('Could not check bundled game plugins:', error)
        }
    }

    async function launchGame() {}

    async function refresh() {
        const request = ++versionRequest
        const gameDirectory = settingsStore.settings.gameDirectory
        if (!gameDirectory) {
            gameVersion.value = null
            bepinexVersion.value = null
            browndustxVersion.value = null
            configurationManagerVersion.value = null
            return
        }

        const commands = ['get_game_version', 'get_bepinex_version', 'get_browndustx_version', 'get_configmanager_version']
        const results = await Promise.allSettled([
            invoke<string | null>(commands[0]),
            invoke<VersionInfo | null>(commands[1]),
            invoke<VersionInfo | null>(commands[2]),
            invoke<VersionInfo | null>(commands[3]),
        ])
        if (request !== versionRequest || settingsStore.settings.gameDirectory !== gameDirectory) return
        results.forEach((result, index) => {
            if (result.status === 'rejected') loggingStore.logError(commands[index], result.reason)
        })
        gameVersion.value = results[0].status === 'fulfilled' ? results[0].value : null
        bepinexVersion.value = results[1].status === 'fulfilled' ? results[1].value : null
        browndustxVersion.value = results[2].status === 'fulfilled' ? results[2].value : null
        configurationManagerVersion.value = results[3].status === 'fulfilled' ? results[3].value : null
    }

    onScopeDispose(() => {
        ++versionRequest
        ++pluginStatusRequest
        ++syncRequest
        clearInterval(periodicPluginSync)
        clearTimeout(retryPluginSync)
    })

    watch(
        () => settingsStore.settings.gameDirectory,
        (gameDirectory) => {
            // always refresh when game directory changes, even if it's null
            clearInterval(periodicPluginSync)
            periodicPluginSync = gameDirectory
                ? setInterval(() => void syncBundledPlugins(), 5 * 60 * 1000)
                : undefined
            isGameRunning.value = false
            bundledPluginUpdates.value = null
            void refreshPluginStatuses()
            void syncBundledPlugins()
            void refresh()
        },
        {
            immediate: true
        }
    )

    watch(() => [
        settingsStore.settings.autoUpdateBrownDustX,
        settingsStore.settings.autoUpdateDating,
        settingsStore.settings.autoUpdateSkins,
    ] as const, (current, previous) => {
        if (current.some((enabled, index) => enabled && !previous[index])) void syncBundledPlugins()
    })

    return {
        gameVersion: readonly(gameVersion),
        bepinexVersion: readonly(bepinexVersion),
        browndustxVersion: readonly(browndustxVersion),
        configurationManagerVersion: readonly(configurationManagerVersion),
        isGameRunning: readonly(isGameRunning),
        bundledPluginUpdates: readonly(bundledPluginUpdates),
        modPreviewVersion: readonly(modPreviewVersion),
        modPreviewInstalled: readonly(modPreviewInstalled),
        refreshPluginStatuses,
        syncBundledPlugins,
        launchGame,
        refresh
    }
})
