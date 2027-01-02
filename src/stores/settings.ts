import { readonly, ref } from "vue";
import { defineStore } from "pinia";
import { invoke } from "@tauri-apps/api/core"
import { useLoggingStore } from "./logging";

export type Language = "en_US" | "zh_CN" | "ja_JP" | "zh_TW" | "ko_KR" | "pt_BR"

export type DebugPluginKey = "modPreview" | "modder" | "gluring"

export interface PluginDevConfig {
    enabled: boolean,
    repoPath?: string | null,
}

export interface DebugModeConfig {
    enabled: boolean,
    modPreview: PluginDevConfig,
    modder: PluginDevConfig,
    gluring: PluginDevConfig,
}

interface Settings {
    theme?: string,
    language?: Language,
    gameDirectory?: string | null,
    stagingDirectory?: string | null,
    assetLibraryDirectory?: string | null,
    searchModsRecursively: boolean,
    syncMethod?: string,
    checkForAppUpdates: boolean,
    autoUpdateModPreview: boolean,
    autoUpdateBrownDustX: boolean,
    autoUpdateDating: boolean,
    autoUpdateSkins: boolean,
    autoUpdateModder: boolean,
    autoUpdateGluRing: boolean,
    autoDownloadGameData: boolean,
    skipUpdateVersion?: string | null,
    autoSyncMods: boolean,
    autoSyncModsDelay: number,
    isFirstLaunch: boolean,
    debugMode?: DebugModeConfig,
}

export const useSettingsStore = defineStore("settings", () => {
    const settings = ref<Settings>({} as Settings)
    const loggingStore = useLoggingStore()

    let loadRequest = 0
    async function loadSettings() {
        const request = ++loadRequest
        const current = await invoke<Settings>("get_settings")
        if (request === loadRequest) settings.value = current
    }

    async function getSettings(): Promise<Settings> {
        // const result = await invoke<Settings>("get_settings");
        // Object.assign(settings, result);
        return invoke<Settings>("get_settings");
    }

    async function saveSettings(value: Partial<Settings>) {
        // ex. {theme: ..., language: ...}
        // ex 2. {gameDirectory: ...}
        return invoke("set_settings", { value }).then((_value) => {
            return loadSettings() // or Object.assign(settings, value)
        })
    }

    async function locateGamePath(): Promise<string[] | null> {
        // [TODO] find on steam too
        try {
            const paths = await invoke<string[]>("locate_game");
            return paths;
        } catch (err) {
            loggingStore.logError("Failed to locate game path", err);
            return null;
        }
    }

    function validateGamePath(path: string): Promise<boolean> {
        return invoke<boolean>("validate_game_path", { path })
    }

    function validateStagingPath(path: string): Promise<boolean> {
        return invoke<boolean>("validate_staging_path", { path })
    }

    function validatePluginRepoPath(plugin: DebugPluginKey, path: string): Promise<boolean> {
        return invoke<boolean>("validate_plugin_repo_path", { plugin, path })
    }

    return {
        settings: readonly(settings),

        loadSettings,
        getSettings,
        saveSettings,

        // BrownDustX
        locateGamePath,
        validateGamePath,
        validateStagingPath,
        validatePluginRepoPath,
    }
})
