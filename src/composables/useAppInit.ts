import { useSettingsStore } from "../stores/settings";
import { useCharactersStore } from "../stores/characters";
import { useProfilesStore } from "../stores/profiles";
import { useModsStore } from "../stores/mods";
import { useLoggingStore } from "../stores/logging";
import { AppUpdateAvailable, useUpdater } from "./useUpdater";
import { globalModals } from "./useGlobalModals";
import { useNotificationStore } from "../stores/notification";
import { useI18n } from "vue-i18n";
import { useGameStore } from "../stores/game";
import { useLocalStorage } from "@vueuse/core";
import { onScopeDispose, watch } from "vue";
import { useModder } from "./useModder";

export function useAppInitializer() {
  const { t } = useI18n()
  const notificationStore = useNotificationStore()
  const loggingStore = useLoggingStore();
  const settingsStore = useSettingsStore();
  const modsStore = useModsStore();
  const gameStore = useGameStore()
  const skipUpdateVersion = useLocalStorage('skipUpdateVersion', '')
  let pendingUpdate: AppUpdateAvailable | null = null

  watch(() => settingsStore.settings.isFirstLaunch, (isFirstLaunch) => {
    if (!isFirstLaunch && pendingUpdate) {
      globalModals.updateAvailable.showModal(pendingUpdate)
      pendingUpdate = null
    }
  })

  const {
    checkForModPreviewUpdate,
    checkForAppUpdate,
    updateGameData,
  } = useUpdater()
  const modder = useModder()

  let initialized = false
  let toolUpdateTimer: ReturnType<typeof setInterval> | undefined
  let toolUpdateCheck: Promise<void> | undefined
  let catalogCheck: Promise<void> | undefined
  let catalogCheckPending = false

  function updateInstalledTools() {
    if (!initialized || toolUpdateCheck) return
    toolUpdateCheck = Promise.allSettled([
      (async () => {
        if (!settingsStore.settings.autoUpdateModPreview) return
        await gameStore.refreshPluginStatuses()
        if (gameStore.modPreviewInstalled && settingsStore.settings.autoUpdateModPreview) {
          await checkForModPreviewUpdate(true, true)
        }
      })(),
      (async () => {
        if (!settingsStore.settings.autoUpdateModder) return
        await modder.refreshModder()
        if (!modder.installed.value) return
        const latest = await modder.checkForModderUpdate()
        if (latest && settingsStore.settings.autoUpdateModder) await modder.installModder(true)
      })(),
    ]).then(results => {
      for (const result of results) {
        if (result.status === 'rejected') loggingStore.logError('Could not update an installed tool:', result.reason)
      }
    }).finally(() => { toolUpdateCheck = undefined })
  }

  watch(() => [
    settingsStore.settings.autoUpdateModPreview,
    settingsStore.settings.autoUpdateModder,
  ] as const, ([preview, modderEnabled], [previousPreview, previousModder]) => {
    if ((preview && !previousPreview) || (modderEnabled && !previousModder)) updateInstalledTools()
  })
  onScopeDispose(() => clearInterval(toolUpdateTimer))

  function refreshGameData() {
    catalogCheckPending = true
    catalogCheck ??= (async () => {
      while (catalogCheckPending) {
        catalogCheckPending = false
        await updateGameData()
        void gameStore.syncBundledPlugins()
      }
    })().finally(() => { catalogCheck = undefined })
  }

  watch(() => [
    settingsStore.settings.assetLibraryDirectory,
    settingsStore.settings.gameDirectory,
  ] as const, ([root, game], [previousRoot, previousGame]) => {
    if (initialized && (root !== previousRoot || game !== previousGame)) refreshGameData()
  })

  async function initializeGamePath(): Promise<string | null> {
    try {
      const saved = settingsStore.settings.gameDirectory
      if (saved && await settingsStore.validateGamePath(saved)) return saved

      const detected = await settingsStore.locateGamePath()
      if (detected?.length !== 1) return null

      const gameDirectory = detected[0]
      await settingsStore.saveSettings({ gameDirectory })
      return gameDirectory
    } catch (error) {
      loggingStore.logError("Error during game directory initialization:", error)
      return null
    }
  }

  async function initialize(): Promise<{ isFirstLaunch: boolean, isBrownDustXOutdated: boolean, isUpdateAvailable: boolean }> {
    loggingStore.logDebug("Starting BD2ModManager");

    const gameDirectory = await initializeGamePath()
    const isFirstLaunch = settingsStore.settings.isFirstLaunch
    if (isFirstLaunch || !gameDirectory) {
      globalModals.welcome.showModal()
    }

    await Promise.all([
      useCharactersStore().loadCharacters(),
      useProfilesStore().loadProfiles(),
    ]);

    await modsStore.discoverMods()
    await gameStore.refresh()

    initialized = true
    refreshGameData()

    await gameStore.refreshPluginStatuses()
    updateInstalledTools()
    toolUpdateTimer = setInterval(updateInstalledTools, 5 * 60 * 1000)

    let updateAvailable: AppUpdateAvailable | null = null

    if (import.meta.env.DEV || settingsStore.settings.checkForAppUpdates) {
      updateAvailable = await checkForAppUpdate()
    }
    
    if (updateAvailable && updateAvailable.versionAvailable !== skipUpdateVersion.value) {
      if (settingsStore.settings.isFirstLaunch) pendingUpdate = updateAvailable
      else globalModals.updateAvailable.showModal(updateAvailable)
    }

    if (gameStore.browndustxVersion?.status === "InstalledButOutdated") {
      notificationStore.add({
        type: "warn",
        title: t('app.notifications.brownDustXOutdated.title'),
        message: t('app.notifications.brownDustXOutdated.message'),
        duration: 10000,
      })
    }

    return {
      isFirstLaunch,
      isBrownDustXOutdated: gameStore.browndustxVersion?.status === "InstalledButOutdated",
      isUpdateAvailable: updateAvailable !== null
    }
  }

  return { initialize };
}
