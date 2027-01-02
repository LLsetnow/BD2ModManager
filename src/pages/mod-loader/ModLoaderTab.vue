<script setup lang="ts">
import { plugins } from '../../pages/generated-plugins'
import { RefreshCcw, AlertTriangle, Heart, Shirt, Puzzle, Settings, Trash2 } from '@lucide/vue';
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useTemplateRef, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { useRouter } from 'vue-router';
import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { openUrl } from '@tauri-apps/plugin-opener';
import { listen } from '@tauri-apps/api/event';

import { type DebugPluginKey, useSettingsStore } from '../../stores/settings';
import { type BundledGamePluginStatus, useGameStore } from '../../stores/game';
import { LogMessage, useModLoaderLogsStore } from '../../stores/modLoaderLogs';
import { useHeader } from '../../composables/useHeader';
import { useConfirm } from '../../plugins/ConfirmService';
import { useLoggingStore } from '../../stores/logging';
import { useNotificationStore } from '../../stores/notification';
import { globalModals } from '../../composables/useGlobalModals';
import Button from '../../components/common/Button.vue';
import GithubInstallModal from './modals/GithubInstallModal.vue';
import ComponentRow from './ComponentRow.vue';
import { listenerScope } from '../../utils/listenerScope'
import { getErrorMessage } from '../../utils/errors';
import { UpdateStatus, useUpdater } from '../../composables/useUpdater';
import { PluginState, Status } from './types';
import { useModder } from '../../composables/useModder';
import { GLURING_RELEASES_URL, useGluRing } from '../../composables/useGluRing';

const { t } = useI18n()
const router = useRouter()
const confirm = useConfirm()
const settingsStore = useSettingsStore()
const gameStore = useGameStore()
const { logs } = useModLoaderLogsStore()
const loggingStore = useLoggingStore()
const notificationStore = useNotificationStore()
const {
    installed: modderInstalled,
    version: modderVersion,
    availableVersion: modderAvailableVersion,
    checking: modderChecking,
    busy: modderBusy,
    progress: modderProgress,
    error: modderError,
    refreshModder,
    checkForModderUpdate,
    installModder,
} = useModder()
const {
    installed: gluringInstalled,
    version: gluringVersion,
    availableVersion: gluringAvailableVersion,
    checking: gluringChecking,
    busy: gluringBusy,
    progress: gluringProgress,
    error: gluringError,
    refreshGluRing,
    checkForGluRingUpdate,
    installGluRing,
    installGluRingFromFile,
} = useGluRing()
const gluringState = computed<PluginState>(() => ({
    status: !gluringInstalled.value ? Status.NotInstalled
        : gluringAvailableVersion.value ? Status.InstalledButOutdated : Status.Installed,
    version: gluringVersion.value,
}))
const gluringMessage = computed(() => {
    if (gluringError.value) return gluringError.value
    if (gluringChecking.value) return t('settingsTab.updates.status.checking')
    if (gluringBusy.value) {
        return gluringProgress.value === null ? t('settingsTab.updates.status.downloading')
            : t('settingsTab.updates.status.downloadProgress', { percent: gluringProgress.value })
    }
    if (gluringAvailableVersion.value) {
        return t('settingsTab.updates.sections.updates.status.updateAvailable', { version: gluringAvailableVersion.value })
    }
    return ''
})
const modderState = computed<PluginState>(() => ({
    status: !modderInstalled.value ? Status.NotInstalled
        : modderAvailableVersion.value ? Status.InstalledButOutdated : Status.Installed,
    version: modderVersion.value,
}))
const modderMessage = computed(() => {
    if (modderError.value) return modderError.value
    if (modderChecking.value) return t('settingsTab.updates.status.checking')
    if (modderBusy.value) {
        return modderProgress.value === null ? t('settingsTab.updates.status.downloading')
            : t('settingsTab.updates.status.downloadProgress', { percent: modderProgress.value })
    }
    if (modderAvailableVersion.value) {
        return t('settingsTab.updates.sections.updates.status.updateAvailable', { version: modderAvailableVersion.value })
    }
    return ''
})

const defaultState = (): PluginState => ({ status: Status.NotInstalled, version: null })

const bepInExState = ref<PluginState>(defaultState())
const brownDustXState = ref<PluginState>(defaultState())
const configurationManagerState = ref<PluginState>(defaultState())
type GamePlugin = 'brownDustX' | typeof plugins[number]['id']
const brownDustXAvailable = ref<string | null>(null)
const pluginAction = ref<{ plugin: GamePlugin; updating: boolean } | null>(null)
const lastCheckedPlugin = ref<GamePlugin | null>(null)
const bundledPlugins = computed(() => gameStore.bundledPluginUpdates)
const { modPreviewUpdate, checkForModPreviewUpdate, downloadAndInstallModPreview, clearModPreviewUpdate } = useUpdater()
const pluginIcons: Record<string, typeof Heart> = { Heart, Shirt }
const dialog = ref<Record<string, boolean>>(Object.fromEntries(plugins.map(entry => [entry.id, false])))
type PageCheck = 'checking' | 'updated' | 'current' | 'unavailable' | 'network' | 'unsigned' | 'invalid' | 'missing'
type PageResults = Partial<Record<'page' | 'mappings', PageCheck>>
const pageChecks = ref<Record<string, PageResults>>({})
async function refreshPage(id: typeof plugins[number]['id']) {
    const directory = settingsStore.settings.gameDirectory
    pageChecks.value[id] = { page: 'checking' }
    try {
        const result = await invoke<PageResults>('refresh_plugin_page', { plugin: id })
        if (settingsStore.settings.gameDirectory === directory) pageChecks.value[id] = result
    } catch (error) {
        if (settingsStore.settings.gameDirectory === directory) pageChecks.value[id] = { page: 'unavailable' }
        console.warn('Plugin page update unavailable', id, error)
    }
}
function pageStatusText(id: string) {
    return Object.entries(pageChecks.value[id] ?? {})
        .sort(([a], [b]) => b.localeCompare(a))
        .map(([kind, status]) => t('modLoaderTab.pageUpdate.' + kind, {
            result: t('modLoaderTab.pageUpdate.' + status),
        }))
        .join('  ·  ')
}
const bundledRows = computed(() => plugins.map(entry => ({
    ...entry, plugin: bundledPlugins.value?.[entry.id]
})))

function bundledPluginStatusText(plugin?: BundledGamePluginStatus) {
    if (!plugin?.installed || plugin.pluginCurrent) return undefined
    if (gameStore.isGameRunning) return t('modLoaderTab.status.waitingForGameExit')
    if (plugin.availableVersion === plugin.pluginVersion) return t('modLoaderTab.status.newPluginBuild')
    if (plugin.availableVersion) return t('modLoaderTab.status.pluginVersionAvailable', { version: plugin.availableVersion })
}

const isBepInExDialogOpen = ref(false)
const isBrownDustXDialogOpen = ref(false)
const isConfigManagerDialogOpen = ref(false)

const MOD_PREVIEW_RELEASES_URL = 'https://github.com/LLsetnow/BD2ModPreview/releases'
const isPreviewDialogOpen = ref(false)
const isModderDialogOpen = ref(false)
const isGluRingDialogOpen = ref(false)
const removingTool = ref<DebugPluginKey | null>(null)
const previewLocalInstalling = ref(false)
const previewLocalError = ref<string | null>(null)

const gameDirectorySet = computed(() => !!settingsStore.settings.gameDirectory)
const bepInExInstalled = computed(() => bepInExState.value.status === Status.Installed)
const isRefreshing = ref(false)
const isChangingComponents = ref(false)
const isFinishingSetup = ref(false)
const setupError = ref<string | null>(null)
let refreshRequest = 0

const installedCount = computed(() => [bepInExState, brownDustXState, configurationManagerState]
    .filter(({ value }) => value.status === Status.Installed || value.status === Status.InstalledButOutdated).length
    + Number(gameStore.modPreviewInstalled))
const previewBusy = computed(() => previewLocalInstalling.value
    || modPreviewUpdate.value?.status === UpdateStatus.CheckingForUpdates
    || modPreviewUpdate.value?.status === UpdateStatus.Downloading
    || modPreviewUpdate.value?.status === UpdateStatus.Updating)
const previewState = computed<PluginState>(() => ({
    status: !gameStore.modPreviewInstalled ? Status.NotInstalled
        : modPreviewUpdate.value?.status === UpdateStatus.UpdateAvailable ? Status.InstalledButOutdated : Status.Installed,
    version: gameStore.modPreviewVersion,
}))
const previewReleaseError = computed(() =>
    modPreviewUpdate.value?.status === UpdateStatus.Failed ? modPreviewUpdate.value.error : null
)
const previewMessage = computed(() => {
    if (previewLocalInstalling.value) return t('settingsTab.updates.status.installing')
    if (previewLocalError.value) return previewLocalError.value
    const update = modPreviewUpdate.value
    if (update?.status === UpdateStatus.Failed) return update.error
    if (update?.status === UpdateStatus.CheckingForUpdates) return t('settingsTab.updates.status.checking')
    if (update?.status === UpdateStatus.Downloading) {
        const { total, downloaded } = update.progress
        return total ? t('settingsTab.updates.status.downloadProgress', { percent: Math.min(100, Math.round(downloaded / total * 100)) })
            : t('settingsTab.updates.status.downloading')
    }
    if (update?.status === UpdateStatus.UpdateAvailable) {
        return t('settingsTab.updates.sections.updates.status.updateAvailable', { version: update.update.versionAvailable })
    }
    return ''
})
const componentActionsDisabled = computed(() => !gameDirectorySet.value || isChangingComponents.value || isFinishingSetup.value)
const actionKeys = 'settingsTab.updates.sections.updates.actions'
const brownDustXHasUpdate = computed(() => brownDustXAvailable.value !== null)
const brownDustXStatusText = computed(() => {
    if (brownDustXAvailable.value) {
        return t(gameStore.isGameRunning ? 'modLoaderTab.status.waitingForGameExit' : 'modLoaderTab.status.pluginVersionAvailable',
            { version: brownDustXAvailable.value })
    }
    if (lastCheckedPlugin.value === 'brownDustX' && brownDustXState.value.status !== Status.InstalledButOutdated) {
        return t('settingsTab.updates.status.upToDate')
    }
})

function gamePluginActionLabel(plugin: GamePlugin, hasUpdate: boolean) {
    if (pluginAction.value?.plugin === plugin) {
        return t(pluginAction.value.updating ? 'settingsTab.updates.status.installing' : `${actionKeys}.checkingForUpdates`)
    }
    return t(`${actionKeys}.${hasUpdate ? 'update' : 'checkForUpdates'}`)
}
const canFinishSetup = computed(() => !isRefreshing.value && !componentActionsDisabled.value && installedCount.value === 4)

function pushLog(level: LogMessage['level'], scope: LogMessage['scope'], message: string) {
    logs.push({ level, scope, message, timestamp: new Date().toISOString() })
    if (logs.length > 500) logs.splice(0, logs.length - 500)
}

function mapInstallError(error: unknown): string {
    if (error && typeof error === 'object' && 'Unknown' in error) error = error.Unknown
    if (typeof error === 'string') {
        if (error.startsWith('RollbackIncomplete: ')) {
            return t('modLoaderTab.errors.rollbackIncomplete', { details: error.slice('RollbackIncomplete: '.length) })
        }
        if (error === 'VersionMismatch') return t('modLoaderTab.errors.versionMismatch')
        if (error === 'GameRunning') return t('common.plugin.gameRunning')
        if (error === 'ManifestNotFound') return t('modLoaderTab.errors.missingManifest')
        if (error === 'InvalidArchive') return t('modLoaderTab.errors.invalidArchive')
        if (error === 'GamePathNotSet') return t('modLoaderTab.errors.gamePathNotSet')
        if (error === 'BepInExNotInstalled') return t('modLoaderTab.errors.bepinexNotInstalled')
        if (error === 'BepInExAlreadyInstalled' || error === 'PluginAlreadyInstalled') return t('modLoaderTab.errors.alreadyInstalled')
    }

    if (typeof error === 'object' && error !== null) {
        const obj = error as Record<string, string>
        const msg = Object.values(obj)[0]
        if ('InvalidBepInExArchive' in obj || 'InvalidPluginArchive' in obj) return t('modLoaderTab.errors.invalidArchive')
        if ('ArchiveNotFound' in obj) return t('modLoaderTab.errors.archiveNotFound', { error: msg })
        if ('ExtractionFailed' in obj) return t('modLoaderTab.errors.extractionFailed', { error: msg })
        if ('DownloadFailed' in obj) return t('modLoaderTab.errors.downloadFailed', { error: msg })
        if ('PluginsStillInstalled' in obj) return t('modLoaderTab.canRemoveReasons.PluginsInstalled')
    }

    return t('modLoaderTab.errors.unknown', { error: String(error) })
}

async function getComponentState(
    command: string,
    scope: LogMessage['scope'],
    installedStatuses: Status[],
    log: boolean
): Promise<PluginState> {
    try {
        const result = await invoke<PluginState | null>(command) ?? defaultState()
        if (log) {
            const installed = installedStatuses.includes(result.status)
            pushLog('info', scope,
                installed
                    ? t('modLoaderTab.logs.versionInstalled', { scope, version: result.version })
                    : t('modLoaderTab.logs.notInstalled', { scope })
            )
        }
        return result
    } catch (error) {
        loggingStore.logError(`Error fetching ${scope} status:`, error)
        pushLog('error', scope, t('modLoaderTab.logs.fetchError', { scope, error }))
        return { status: Status.Unavailable, version: null }
    }
}

async function initialize(log = true) {
    const request = ++refreshRequest
    const directory = settingsStore.settings.gameDirectory
    if (!directory) {
        bepInExState.value = defaultState()
        brownDustXState.value = defaultState()
        configurationManagerState.value = defaultState()
        isRefreshing.value = false
        return false
    }

    isRefreshing.value = true
    const [bdx, bepinex, configManager] = await Promise.all([
        getComponentState('get_browndustx_version', 'BrownDustX', [Status.Installed, Status.InstalledButOutdated], log),
        getComponentState('get_bepinex_version', 'BepInEx', [Status.Installed], log),
        getComponentState('get_configmanager_version', 'Configuration Manager', [Status.Installed], log),
        gameStore.refreshPluginStatuses(),
    ])
    if (request !== refreshRequest || directory !== settingsStore.settings.gameDirectory) return false
    brownDustXState.value = bdx
    bepInExState.value = bepinex
    configurationManagerState.value = configManager
    isRefreshing.value = false
    return true
}

async function finishSetup() {
    const path = settingsStore.settings.gameDirectory
    if (!path || !canFinishSetup.value) return
    isFinishingSetup.value = true
    setupError.value = null
    try {
        if (!await settingsStore.validateGamePath(path) || path !== settingsStore.settings.gameDirectory) {
            globalModals.welcome.showModal()
            return
        }
        if (!await initialize(false) || installedCount.value !== 4) return
        await settingsStore.saveSettings({ isFirstLaunch: false })
        await router.push({ name: 'mods' })
    } catch (error) {
        setupError.value = mapInstallError(error)
    } finally {
        isFinishingSetup.value = false
    }
}

async function installComponent(command: string, scope: LogMessage['scope'], source: { path: string } | { url: string }) {
    if (componentActionsDisabled.value) return
    isChangingComponents.value = true
    try {
        setupError.value = null
        const message = 'path' in source ? 'installingFromArchive' : 'installingFromUrl'
        pushLog('info', scope, t(`modLoaderTab.logs.${message}`, { scope, ...source }))
        await invoke(command, source)
        pushLog('success', scope, t('modLoaderTab.logs.installedSuccess', { scope }))
        if (command === 'install_bepinex') await gameStore.syncBundledPlugins()
        await initialize()
    } catch (error) {
        setupError.value = t('modLoaderTab.logs.installError', { scope, error: mapInstallError(error) })
        pushLog('error', scope, setupError.value)
    } finally {
        isChangingComponents.value = false
    }
}

async function installGamePlugin(command: string, tag: string) {
    if (componentActionsDisabled.value || !bepInExInstalled.value || gameStore.isGameRunning) return
    isChangingComponents.value = true
    setupError.value = null
    try {
        await invoke(command, { tag })
        await gameStore.refreshPluginStatuses()
    } catch (error) {
        if (error === 'GameRunning') await gameStore.syncBundledPlugins()
        else if (error === 'PluginReleaseChanged') setupError.value = t('modLoaderTab.modals.installFromGithub.failedToLoadVersions')
        else setupError.value = getErrorMessage(t, error)
    } finally {
        isChangingComponents.value = false
    }
}

async function checkOrUpdateGamePlugin(plugin: GamePlugin, updating: boolean) {
    const gameDirectory = settingsStore.settings.gameDirectory
    if (componentActionsDisabled.value || !gameDirectory || (updating && gameStore.isGameRunning)) return
    isChangingComponents.value = true
    pluginAction.value = { plugin, updating }
    lastCheckedPlugin.value = null
    setupError.value = null
    try {
        if (plugin === 'brownDustX') {
            if (updating) {
                await invoke('update_browndustx', { gameDirectory })
                if (settingsStore.settings.gameDirectory === gameDirectory) {
                    brownDustXAvailable.value = null
                    await initialize(false)
                }
            } else {
                const version = await invoke<string | null>('check_browndustx_update')
                if (settingsStore.settings.gameDirectory === gameDirectory) brownDustXAvailable.value = version
            }
        } else {
            const command = updating ? 'update_bundled_plugin' : 'check_bundled_plugin_update'
            // Let both independent requests finish before releasing the shared button.
            const [program] = await Promise.allSettled([
                invoke(command, { plugin, gameDirectory }),
                refreshPage(plugin),
            ])
            if (program.status === 'rejected') throw program.reason
            if (settingsStore.settings.gameDirectory !== gameDirectory) return
            await gameStore.refreshPluginStatuses()
        }
        if (settingsStore.settings.gameDirectory === gameDirectory) lastCheckedPlugin.value = plugin
    } catch (error) {
        loggingStore.logError('Could not check or update game plugin:', error)
        const scope: LogMessage['scope'] = plugin === 'brownDustX' ? 'BrownDustX' : 'All'
        const message = error === 'GameRunning'
            ? t('common.plugin.gameRunning')
            : getErrorMessage(t, error)
        pushLog('error', scope, message)
        setupError.value = message
    } finally {
        pluginAction.value = null
        isChangingComponents.value = false
    }
}

async function removeGamePlugin(command: string, confirmation: string) {
    if (componentActionsDisabled.value || gameStore.isGameRunning) return
    const result = await confirm.confirm({
        title: t(`modLoaderTab.confirmations.${confirmation}.title`),
        message: t(`modLoaderTab.confirmations.${confirmation}.message`),
        acceptButton: { label: t(`modLoaderTab.confirmations.${confirmation}.actions.confirm`) },
        rejectButton: { label: t('common.actions.cancel') },
    })
    if (!result.confirmed || componentActionsDisabled.value || gameStore.isGameRunning) return
    isChangingComponents.value = true
    setupError.value = null
    try {
        await invoke(command)
        await gameStore.refreshPluginStatuses()
    } catch (error) {
        setupError.value = error === 'PluginRemovalFailed'
            ? t('errors.AppError.Unknown')
            : getErrorMessage(t, error)
    } finally {
        isChangingComponents.value = false
    }
}

function toolInDeveloperMode(tool: DebugPluginKey) {
    const debug = settingsStore.settings.debugMode
    return Boolean(debug?.enabled && debug[tool]?.enabled)
}

async function loadPreviewRelease() {
    previewLocalError.value = null
    const update = await checkForModPreviewUpdate()
    return update?.versionAvailable ?? null
}

async function installOrUpdatePreview(expectedVersion?: string) {
    if (previewBusy.value || removingTool.value || toolInDeveloperMode('modPreview')) return
    previewLocalError.value = null
    const pending = modPreviewUpdate.value
    if (pending?.status === UpdateStatus.UpdateAvailable && (!expectedVersion || pending.update.versionAvailable === expectedVersion)) {
        try {
            await downloadAndInstallModPreview(false, expectedVersion)
        } catch {
            // The updater reports failed downloads and installations.
        }
    } else if (!expectedVersion) {
        await checkForModPreviewUpdate()
    }
}

async function installModPreviewFromFile(path: string) {
    if (previewBusy.value || removingTool.value || toolInDeveloperMode('modPreview')) return
    previewLocalInstalling.value = true
    previewLocalError.value = null
    setupError.value = null
    try {
        const version = await invoke<string>('install_mod_preview_from_file', { path })
        clearModPreviewUpdate()
        await gameStore.refreshPluginStatuses()
        pushLog('success', 'All', t('modLoaderTab.logs.installedSuccess', { scope: 'BD2ModPreview' }))
        notificationStore.add({
            type: 'success',
            title: 'BD2ModPreview',
            message: t('modLoaderTab.logs.versionInstalled', { scope: 'BD2ModPreview', version }),
        })
    } catch (error) {
        const message = getErrorMessage(t, error)
        previewLocalError.value = message
        loggingStore.logError('Could not install BD2ModPreview from file:', error)
        pushLog('error', 'All', t('modLoaderTab.logs.installError', { scope: 'BD2ModPreview', error: message }))
        notificationStore.add({
            type: 'error',
            title: 'BD2ModPreview',
            message,
        })
    } finally {
        previewLocalInstalling.value = false
    }
}

async function promptForModPreviewFile() {
    if (previewBusy.value || removingTool.value || toolInDeveloperMode('modPreview')) return
    const selected = await open({
        title: t('modLoaderTab.fileDialog.modPreviewTitle'),
        multiple: false,
        filters: [{ name: t('modLoaderTab.fileDialog.modPreviewFilter'), extensions: ['exe', 'zip'] }]
    })
    if (selected && typeof selected === 'string') {
        await installModPreviewFromFile(selected)
    }
}

async function installOrUpdateModder(expectedVersion?: string) {
    if (modderBusy.value || modderChecking.value || removingTool.value || toolInDeveloperMode('modder')) return
    if (expectedVersion || modderAvailableVersion.value) await installModder(false, expectedVersion)
    else await checkForModderUpdate()
}

async function installOrUpdateGluRing(expectedVersion?: string) {
    if (gluringBusy.value || gluringChecking.value || removingTool.value || toolInDeveloperMode('gluring')) return
    if (expectedVersion || gluringAvailableVersion.value) await installGluRing(false, expectedVersion)
    else await checkForGluRingUpdate()
}

async function promptForGluRingFile() {
    if (gluringBusy.value || removingTool.value || toolInDeveloperMode('gluring')) return
    const selected = await open({
        title: t('modLoaderTab.fileDialog.gluringTitle'),
        multiple: false,
        filters: [{ name: t('modLoaderTab.fileDialog.gluringFilter'), extensions: ['exe', 'zip'] }]
    })
    if (selected && typeof selected === 'string') {
        await installGluRingFromFile(selected)
    }
}

async function removeTool(tool: DebugPluginKey, name: string) {
    const busy = () => tool === 'modPreview'
        ? previewBusy.value
        : tool === 'gluring'
            ? gluringBusy.value || gluringChecking.value
            : modderBusy.value || modderChecking.value
    if (busy() || removingTool.value || toolInDeveloperMode(tool)) return
    const result = await confirm.confirm({
        title: t('modLoaderTab.confirmations.removeTool.title', { name }),
        message: t('modLoaderTab.confirmations.removeTool.message', { name }),
        acceptButton: { label: t('modLoaderTab.actions.remove') },
        rejectButton: { label: t('common.actions.cancel') },
    })
    if (!result.confirmed || busy() || removingTool.value || toolInDeveloperMode(tool)) return
    removingTool.value = tool
    setupError.value = null
    try {
        await invoke(tool === 'modPreview' ? 'uninstall_mod_preview' : tool === 'gluring' ? 'uninstall_gluring' : 'uninstall_modder')
        if (tool === 'modPreview') clearModPreviewUpdate()
    } catch (error) {
        loggingStore.logError('Could not remove tool:', name, error)
        setupError.value = t('modLoaderTab.confirmations.removeTool.failed', { name })
    } finally {
        await Promise.allSettled([gameStore.refreshPluginStatuses(), refreshModder(), refreshGluRing()])
        removingTool.value = null
    }
}

const installFromArchive = (command: string, scope: LogMessage['scope'], path: string) => installComponent(command, scope, { path })
const installFromUrl = (command: string, scope: LogMessage['scope'], url: string) => installComponent(command, scope, { url })

async function promptForArchive(title: string, command: string, scope: LogMessage['scope']) {
    const selected = await open({
        title,
        multiple: false,
        filters: [{ name: t('modLoaderTab.fileDialog.archiveFilter'), extensions: ['zip'] }]
    })
    if (selected && typeof selected === 'string') {
        await installFromArchive(command, scope, selected)
    }
}

async function uninstallComponent(command: string, confirmKey: string, scope: LogMessage['scope']) {
    if (componentActionsDisabled.value) return
    const directory = settingsStore.settings.gameDirectory
    const result = await confirm.confirm({
        title: t(`modLoaderTab.confirmations.${confirmKey}.title`),
        message: t(`modLoaderTab.confirmations.${confirmKey}.message`),
        acceptButton: { label: t(`modLoaderTab.confirmations.${confirmKey}.actions.confirm`) },
        rejectButton: { label: t('common.actions.cancel') },
    })
    if (result.confirmed && !componentActionsDisabled.value && directory === settingsStore.settings.gameDirectory) {
        setupError.value = null
        isChangingComponents.value = true
        try {
            pushLog('info', scope, t('modLoaderTab.logs.uninstalling', { scope }))
            await invoke(command)
            pushLog('success', scope, t('modLoaderTab.logs.uninstalledSuccess', { scope }))
            await initialize()
        } catch (error) {
            setupError.value = t('modLoaderTab.logs.uninstallError', { scope, error: mapInstallError(error) })
            pushLog('error', scope, setupError.value)
        } finally {
            isChangingComponents.value = false
        }
    }
}

const drops = listenerScope()
let disposed = false

async function setupDragAndDrop() {
    await drops.start(active => listen<{ paths: string[] }>("tauri://drag-drop", async (event) => {
        for (const path of event.payload.paths) {
            if (!active()) return
            const lower = path.toLowerCase()
            const filename = lower.split(/[\\/]/).pop() ?? lower
            if (filename.includes('modpreview') && (lower.endsWith('.exe') || lower.endsWith('.zip'))) {
                await installModPreviewFromFile(path)
                continue
            }
            if (!lower.endsWith('.zip')) {
                pushLog('warn', 'All', t('modLoaderTab.logs.unsupportedFile', { path }))
                continue
            }
            // Determine the component from its contents, not its parent folder name.
            const archiveType = await invoke<string | null>('determine_archive_type', { path }).catch(() => null)
            if (!active()) return
            if (archiveType === 'BEPINEX') await installFromArchive('install_bepinex', 'BepInEx', path)
            else if (archiveType === 'BROWNDUSTX') await installFromArchive('install_browndustx', 'BrownDustX', path)
            else if (archiveType === 'CONFIGMANAGER') await installFromArchive('install_configmanager', 'Configuration Manager', path)
            else pushLog('warn', 'All', t('modLoaderTab.logs.unknownArchiveType', { path }))
        }
    }))
}

onMounted(async () => {
    if (router.currentRoute.value.hash === '#bd-modder') await nextTick(() => document.getElementById('bd-modder')?.scrollIntoView())
    if (router.currentRoute.value.hash === '#bd2-gluring') await nextTick(() => document.getElementById('bd2-gluring')?.scrollIntoView())
    refreshModder()
    refreshGluRing()
        .then(() => { if (modderInstalled.value) return checkForModderUpdate() })
        .catch(error => loggingStore.logError('Could not check BD Modder:', error))
    if (settingsStore.settings.gameDirectory) {
        void gameStore.syncBundledPlugins()
        await initialize(false)
    }
    if (!disposed) await setupDragAndDrop().catch(error => loggingStore.logError('Drag/drop registration failed', error))
})

onBeforeUnmount(() => {
    disposed = true
    ++refreshRequest
    drops.stop()
})

watch(() => settingsStore.settings.gameDirectory, async (newPath) => {
    setupError.value = null
    pageChecks.value = {}
    brownDustXAvailable.value = null
    lastCheckedPlugin.value = null
    if (newPath) {
        pushLog('info', 'All', t('modLoaderTab.logs.gameDirectorySet', { path: newPath }))
        await initialize()
    } else {
        pushLog('warn', 'All', t('modLoaderTab.logs.gameDirectoryUnset'))
        await initialize(false)
    }
})

watch(() => gameStore.browndustxVersion?.version, (version, previousVersion) => {
    if (version === previousVersion) return
    brownDustXAvailable.value = null
    if (settingsStore.settings.gameDirectory) void initialize(false)
})


useHeader({
    title: computed(() => t('modLoaderTab.title')),
    subtitle: computed(() => t('modLoaderTab.subtitle')),
    buttons: [{
        label: computed(() => t('common.actions.refresh')),
        icon: RefreshCcw,
        class: "flex justify-center items-center gap-1 mt-1 px-4 py-1 rounded-sm transition-colors duration-200 border border-border-default cursor-pointer",
        action: async () => {
            if (isFinishingSetup.value) return
            await Promise.all([
                gameStore.refreshPluginStatuses().then(() => gameStore.modPreviewInstalled ? checkForModPreviewUpdate() : null),
                refreshModder().then(() => modderInstalled.value ? checkForModderUpdate() : null),
                refreshGluRing().then(() => gluringInstalled.value ? checkForGluRingUpdate() : null),
            ])
            await initialize(true)
        }
    }]
})

const logsContainer = useTemplateRef<HTMLElement | null>('logsContainer')
watch(() => logs[logs.length - 1], async () => {
    await nextTick()
    if (logsContainer.value) logsContainer.value.scrollTop = logsContainer.value.scrollHeight
}, { flush: 'post' })

const BEPINEX_RELEASES_URL = 'https://api.github.com/repos/BepInEx/BepInEx/releases'
const BEPINEX_RECOMMENDED_VERSION = 'v5.4.22'
const BEPINEX_ASSETS_FILTER_REGEX = /win[_-]x64|BepInEx_x64_|(?:Mono|IL2CPP)_x64_/i

const BROWNDUSTX_RELEASES_URL = 'https://api.github.com/repos/LLsetnow/BrownDustPlugin/releases?per_page=100'
const BROWNDUSTX_RECOMMENDED_VERSION = 'latest'
const BROWNDUSTX_ASSETS_FILTER_REGEX = /BrownDustX/i

const CONFIGMANAGER_RELEASES_URL = 'https://api.github.com/repos/bepinex/BepInEx.ConfigurationManager/releases'
const CONFIGMANAGER_RECOMMENDED_VERSION = 'v18.2'
const CONFIGMANAGER_ASSETS_FILTER_REGEX = /BepInEx/i
const BUNDLED_PLUGINS_RELEASES_URL = 'https://api.github.com/repos/LLsetnow/BrownDustPlugin/releases?per_page=100'
</script>

<template>
    <div class="h-full min-h-0 overflow-y-auto" :aria-busy="isRefreshing || isChangingComponents">
        <GithubInstallModal v-model:show="isBepInExDialogOpen"
            :title="$t('modLoaderTab.modals.installFromGithub.bepinexTitle')" component-name="BepInEx" @close="isBepInExDialogOpen = false"
            @on-version-select="(downloadUrl) => installFromUrl('install_bepinex', 'BepInEx', downloadUrl)" :releases-url="BEPINEX_RELEASES_URL"
            :recommended-version="BEPINEX_RECOMMENDED_VERSION" :assets-filter-regex="BEPINEX_ASSETS_FILTER_REGEX" />

        <GithubInstallModal v-model:show="isBrownDustXDialogOpen"
            :title="$t('modLoaderTab.modals.installFromGithub.browndustxTitle')" component-name="BrownDustX" @close="isBrownDustXDialogOpen = false"
            @on-version-select="(downloadUrl) => installFromUrl('install_browndustx', 'BrownDustX', downloadUrl)" :releases-url="BROWNDUSTX_RELEASES_URL"
            :recommended-version="BROWNDUSTX_RECOMMENDED_VERSION" :assets-filter-regex="BROWNDUSTX_ASSETS_FILTER_REGEX" />

        <GithubInstallModal v-model:show="isConfigManagerDialogOpen"
            :title="$t('modLoaderTab.modals.installFromGithub.configManagerTitle')" component-name="Configuration Manager"
            @close="isConfigManagerDialogOpen = false" @on-version-select="(downloadUrl) => installFromUrl('install_configmanager', 'Configuration Manager', downloadUrl)"
            :releases-url="CONFIGMANAGER_RELEASES_URL" :recommended-version="CONFIGMANAGER_RECOMMENDED_VERSION"
            :assets-filter-regex="CONFIGMANAGER_ASSETS_FILTER_REGEX" />

        <GithubInstallModal v-for="entry in plugins" :key="entry.id" v-model:show="dialog[entry.id]"
            :component-name="entry.name" :assets-filter-regex="new RegExp(entry.name, 'i')"
            :releases-url="BUNDLED_PLUGINS_RELEASES_URL" install-recommended-only
            @close="dialog[entry.id] = false"
            @on-version-select="(_url, tag) => installGamePlugin(entry.install, tag)" />

        <GithubInstallModal v-model:show="isPreviewDialogOpen" component-name="BD2ModPreview"
            :load-recommended="loadPreviewRelease" install-recommended-only
            :error-message="previewReleaseError"
            :releases-page-url="MOD_PREVIEW_RELEASES_URL"
            allow-local-install
            @close="isPreviewDialogOpen = false"
            @install-from-file="promptForModPreviewFile"
            @on-version-select="(_url, version) => installOrUpdatePreview(version)" />

        <GithubInstallModal v-model:show="isModderDialogOpen" component-name="BD Modder"
            :load-recommended="checkForModderUpdate" install-recommended-only
            @close="isModderDialogOpen = false"
            @on-version-select="(_url, version) => installOrUpdateModder(version)" />

        <GithubInstallModal v-model:show="isGluRingDialogOpen" :component-name="$t('sidebar.tabs.gluring')"
            :load-recommended="checkForGluRingUpdate" install-recommended-only
            :releases-page-url="GLURING_RELEASES_URL"
            allow-local-install
            @close="isGluRingDialogOpen = false"
            @install-from-file="promptForGluRingFile"
            @on-version-select="(_url, version) => installOrUpdateGluRing(version)" />

        <div class="flex flex-col px-4 pt-2 pb-4 gap-4">

            <section v-if="settingsStore.settings.isFirstLaunch"
                class="rounded-md border border-border-default bg-surface-card p-3 flex flex-col gap-2"
                aria-labelledby="plugin-setup-title">
                <div class="flex flex-wrap items-center justify-between gap-2">
                    <h3 id="plugin-setup-title" class="text-sm font-semibold text-text-primary">{{ $t('modLoaderTab.setup.title') }}</h3>
                    <p aria-live="polite" class="text-xs text-text-secondary">
                        {{ $t('modLoaderTab.setup.progress', { count: installedCount }) }}
                    </p>
                </div>
                <p class="text-xs text-text-secondary">{{ $t('modLoaderTab.setup.description') }}</p>
                <div class="flex flex-wrap items-center justify-end gap-2">
                    <Button variant="text" size="sm" :label="$t('modLoaderTab.setup.back')"
                        :disabled="isChangingComponents || isFinishingSetup" @click="globalModals.welcome.showModal()" />
                    <Button variant="primary" size="sm" :label="$t('modLoaderTab.setup.finish')"
                        :disabled="!canFinishSetup" @click="finishSetup" />
                </div>
            </section>

            <p v-if="setupError" role="alert" class="feedback-error">{{ setupError }}</p>

            <div class="manager-panel">
                <h3 class="section-title">
                    {{ $t('modLoaderTab.labels.frameworkAndPlugins') }}
                </h3>

                <section class="mb-2">
                    <p v-if="!gameDirectorySet" class="text-error text-sm">
                        {{ $t("modLoaderTab.messages.gameDirectoryNotSet") }}
                    </p>
                    <p v-else class="text-text-secondary text-xs flex items-baseline gap-1.5">
                        <span class="shrink-0">{{ $t("modLoaderTab.labels.gameDirectory") }}</span>
                        <span class="text-text-secondary font-mono truncate" :title="settingsStore.settings.gameDirectory ?? undefined">{{ settingsStore.settings.gameDirectory }}</span>
                    </p>
                </section>

                <p v-if="bepInExInstalled && gameStore.isGameRunning && bundledRows.some(row => !row.plugin?.pluginCurrent)"
                    class="mb-2 text-xs text-warning" role="status">
                    {{ $t('common.plugin.gameRunning') }}
                </p>

                <div class="flex flex-col">
                    <ComponentRow label="BepInEx" :description="$t('modLoaderTab.descriptions.bepinex')"
                        :state="bepInExState" :disabled="componentActionsDisabled || isRefreshing" :show-github="true"
                        @install-from-github="isBepInExDialogOpen = true"
                        @install="promptForArchive($t('modLoaderTab.fileDialog.bepinexTitle'), 'install_bepinex', 'BepInEx')"
                        @remove="uninstallComponent('uninstall_bepinex', 'removeBepInEx', 'BepInEx')" />
                    <ComponentRow label="BrownDustX" :description="$t('modLoaderTab.descriptions.browndustx')"
                        :state="brownDustXState" :disabled="componentActionsDisabled || isRefreshing" :show-github="true" :requires-bep-in-ex="true"
                        :bep-in-ex-installed="bepInExInstalled" :status-text="brownDustXStatusText"
                        @install-from-github="isBrownDustXDialogOpen = true"
                        @install="promptForArchive($t('modLoaderTab.fileDialog.browndustxTitle'), 'install_browndustx', 'BrownDustX')"
                        @remove="uninstallComponent('uninstall_browndustx', 'removeBrownDustX', 'BrownDustX')">
                        <template #installed-actions>
                            <Button variant="text" :label="gamePluginActionLabel('brownDustX', brownDustXHasUpdate)"
                                :disabled="componentActionsDisabled || isRefreshing || (brownDustXHasUpdate && gameStore.isGameRunning)"
                                @click="checkOrUpdateGamePlugin('brownDustX', brownDustXHasUpdate)" />
                        </template>
                    </ComponentRow>
                    <ComponentRow label="Configuration Manager"
                        :description="$t('modLoaderTab.descriptions.configurationManager')"
                        :state="configurationManagerState" :disabled="componentActionsDisabled || isRefreshing" :show-github="true"
                        :requires-bep-in-ex="true" :bep-in-ex-installed="bepInExInstalled"
                        @install-from-github="isConfigManagerDialogOpen = true"
                        @install="promptForArchive($t('modLoaderTab.fileDialog.configManagerTitle'), 'install_configmanager', 'Configuration Manager')"
                        @remove="uninstallComponent('uninstall_configmanager', 'removeConfigManager', 'Configuration Manager')" />
                </div>
            </div>

            <section class="manager-panel" aria-labelledby="tools-title">
                <h3 id="tools-title" class="section-title">
                    {{ $t('modLoaderTab.labels.tools') }}
                </h3>
                <ComponentRow label="BD2ModPreview" :description="$t('modLoaderTab.descriptions.modPreview')"
                    :state="previewState" managed show-github
                    :disabled="previewBusy || isFinishingSetup || removingTool !== null || toolInDeveloperMode('modPreview')"
                    @install="promptForModPreviewFile"
                    @install-from-github="isPreviewDialogOpen = true" @remove="removeTool('modPreview', 'BD2ModPreview')">
                    <template #installed-actions>
                        <Button v-if="!toolInDeveloperMode('modPreview')" variant="text"
                            :disabled="previewBusy || isFinishingSetup || removingTool !== null"
                            :label="$t(previewState.status === Status.InstalledButOutdated ? `${actionKeys}.update` : `${actionKeys}.checkForUpdates`)"
                            @click="installOrUpdatePreview()" />
                    </template>
                </ComponentRow>
                <p v-if="toolInDeveloperMode('modPreview')" class="text-xs pb-2 text-text-secondary">
                    {{ $t('modLoaderTab.confirmations.removeTool.developerMode') }}
                </p>
                <div v-else-if="previewMessage" class="flex flex-wrap items-center gap-2 pb-2" aria-live="polite">
                    <p class="text-xs"
                        :class="previewLocalError || modPreviewUpdate?.status === UpdateStatus.Failed ? 'text-error' : 'text-text-secondary'">
                        {{ previewMessage }}
                    </p>
                    <Button
                        v-if="!toolInDeveloperMode('modPreview') && (previewLocalError || modPreviewUpdate?.status === UpdateStatus.Failed)"
                        variant="text" size="sm"
                        :disabled="previewBusy || isFinishingSetup || removingTool !== null"
                        :label="$t('modLoaderTab.actions.selectFile')"
                        @click="promptForModPreviewFile" />
                    <Button
                        v-if="!toolInDeveloperMode('modPreview') && (previewLocalError || modPreviewUpdate?.status === UpdateStatus.Failed)"
                        variant="text" size="sm"
                        :label="$t('modLoaderTab.modals.installFromGithub.actions.openReleasesPage')"
                        @click="openUrl(MOD_PREVIEW_RELEASES_URL)" />
                </div>
                <div id="bd-modder">
                    <ComponentRow label="BD Modder" :description="$t('modLoaderTab.descriptions.modder')"
                        :state="modderState" managed show-github github-only
                        :disabled="modderBusy || modderChecking || removingTool !== null || toolInDeveloperMode('modder')"
                        @install-from-github="isModderDialogOpen = true" @remove="removeTool('modder', 'BD Modder')">
                        <template #installed-actions>
                            <Button v-if="!toolInDeveloperMode('modder')" variant="text"
                                :disabled="modderBusy || modderChecking || removingTool !== null"
                                :label="$t(modderState.status === Status.InstalledButOutdated ? `${actionKeys}.update` : `${actionKeys}.checkForUpdates`)"
                                @click="installOrUpdateModder()" />
                        </template>
                    </ComponentRow>
                    <p v-if="toolInDeveloperMode('modder')" class="text-xs pb-2 text-text-secondary">
                        {{ $t('modLoaderTab.confirmations.removeTool.developerMode') }}
                    </p>
                    <p v-else-if="modderMessage" class="text-xs pb-2" aria-live="polite"
                        :class="modderError ? 'text-error' : 'text-text-secondary'">
                        {{ modderMessage }}
                    </p>
                </div>
                <div id="bd2-gluring">
                    <ComponentRow :label="$t('sidebar.tabs.gluring')" :description="$t('modLoaderTab.descriptions.gluring')"
                        :state="gluringState" managed show-github
                        :disabled="gluringBusy || gluringChecking || removingTool !== null || toolInDeveloperMode('gluring')"
                        @install="promptForGluRingFile"
                        @install-from-github="isGluRingDialogOpen = true"
                        @remove="removeTool('gluring', $t('sidebar.tabs.gluring'))">
                        <template #installed-actions>
                            <Button v-if="!toolInDeveloperMode('gluring')" variant="text"
                                :disabled="gluringBusy || gluringChecking || removingTool !== null"
                                :label="$t(gluringState.status === Status.InstalledButOutdated ? `${actionKeys}.update` : `${actionKeys}.checkForUpdates`)"
                                @click="installOrUpdateGluRing()" />
                        </template>
                    </ComponentRow>
                    <p v-if="toolInDeveloperMode('gluring')" class="text-xs pb-2 text-text-secondary">
                        {{ $t('modLoaderTab.confirmations.removeTool.developerMode') }}
                    </p>
                    <div v-else-if="gluringMessage" class="flex flex-wrap items-center gap-2 pb-2" aria-live="polite">
                        <p class="text-xs" :class="gluringError ? 'text-error' : 'text-text-secondary'">
                            {{ gluringMessage }}
                        </p>
                        <Button
                            v-if="gluringError"
                            variant="text" size="sm"
                            :disabled="gluringBusy || removingTool !== null"
                            :label="$t('modLoaderTab.actions.selectFile')"
                            @click="promptForGluRingFile" />
                        <Button
                            v-if="gluringError"
                            variant="text" size="sm"
                            :label="$t('modLoaderTab.modals.installFromGithub.actions.openReleasesPage')"
                            @click="openUrl(GLURING_RELEASES_URL)" />
                    </div>
                </div>
            </section>

            <section aria-labelledby="plugin-manager-title">
                <h3 id="plugin-manager-title" class="section-title">
                    {{ $t('modLoaderTab.labels.pluginManager') }}
                </h3>
                <div class="grid gap-3 grid-cols-[repeat(auto-fit,minmax(min(100%,320px),1fr))]">
                    <article v-for="row in bundledRows" :key="row.id" class="rounded-lg overflow-hidden border border-border-default bg-surface-panel">
                        <div class="relative isolate overflow-hidden text-white px-4 py-3"
                            :style="{ background: 'linear-gradient(115deg, #171b29, ' + row.color + ')' }">
                            <component :is="pluginIcons[row.icon] ?? Puzzle" aria-hidden="true"
                                class="absolute -right-3 -bottom-6 size-36 opacity-15 -rotate-12 -z-10" />
                            <div class="flex items-center gap-2 text-xs">
                                <span class="rounded-full px-2 py-0.5" :class="!row.plugin?.installed ? 'bg-white/15' : row.plugin.pluginCurrent ? 'bg-emerald-700' : 'bg-amber-800'">
                                    {{ bundledPluginStatusText(row.plugin) ?? (lastCheckedPlugin === row.id && Object.values(pageChecks[row.id] ?? {}).every(status => status === 'current' || status === 'updated') ? $t('settingsTab.updates.status.upToDate') : $t(row.plugin?.installed ? 'modLoaderTab.status.installed' : 'modLoaderTab.status.notInstalled')) }}
                                </span>
                                <span v-if="row.plugin?.pluginVersion">v{{ row.plugin.pluginVersion }}</span>
                                <span class="ml-auto opacity-80">{{ row.author }}</span>
                            </div>
                            <h4 class="font-semibold mt-4">{{ $t(row.label) }}</h4>
                            <p class="text-xs mt-1 opacity-90">{{ $t(row.description) }}</p>
                        </div>
                        <div class="flex min-w-0 flex-wrap items-center gap-1 px-2 py-1.5 bg-surface-panel">
                            <template v-if="row.plugin?.installed">
                                <Button variant="text" :icon="Settings" :label="$t('sidebar.tabs.settings')"
                                    @click="router.push({ name: row.route })" />
                                <span role="status" class="min-w-0 flex-1 truncate text-xs text-text-secondary"
                                    :title="pageStatusText(row.id)">{{ pageStatusText(row.id) }}</span>
                                <Button variant="text" class="ml-auto"
                                    :label="gamePluginActionLabel(row.id, !row.plugin.pluginCurrent && !gameStore.isGameRunning)"
                                    :disabled="componentActionsDisabled || isRefreshing"
                                    @click="checkOrUpdateGamePlugin(row.id, !row.plugin.pluginCurrent && !gameStore.isGameRunning)" />
                                <Button variant="text" :icon="Trash2" :label="$t('modLoaderTab.actions.remove')"
                                    :disabled="componentActionsDisabled || isRefreshing || gameStore.isGameRunning"
                                    @click="removeGamePlugin(row.uninstall, row.confirmation)" />
                            </template>
                            <Button v-else variant="text" :label="$t('modLoaderTab.actions.installFromGithub')"
                                :disabled="!row.plugin || componentActionsDisabled || isRefreshing || gameStore.isGameRunning || !bepInExInstalled"
                                @click="dialog[row.id] = true" />
                        </div>
                    </article>
                </div>
            </section>

            <div class="flex flex-col gap-1 empty:hidden">
                <p v-if="bepInExState.status === Status.Installed && brownDustXState.status === Status.NotInstalled"
                    class="text-warning flex gap-1.5 items-center text-xs">
                    <AlertTriangle class="inline w-4 h-4 shrink-0" />
                    {{ $t("modLoaderTab.messages.brownDustXMissing") }}
                </p>
                <p v-if="configurationManagerState.status === Status.NotInstalled && brownDustXState.status === Status.Installed"
                    class="text-warning flex gap-1.5 items-center text-xs">
                    <AlertTriangle class="inline w-4 h-4 shrink-0" />
                    {{ $t("modLoaderTab.messages.configurationManagerMissing") }}
                </p>
                <p v-if="brownDustXState.status === Status.BepInExMissing"
                    class="text-warning flex gap-1.5 items-center text-xs">
                    <AlertTriangle class="inline w-4 h-4 shrink-0" />
                    {{ $t("modLoaderTab.messages.bepinexMissing") }}
                </p>
            </div>

            <div v-if="gameDirectorySet"
                class="p-3 rounded-lg border border-dashed border-border-default text-center text-sm text-text-secondary">
                {{ $t("modLoaderTab.messages.dragAndDrop") }}
            </div>

            <div class="flex-1 flex flex-col min-h-32">
                <h3 class="section-title">
                    {{ $t('modLoaderTab.labels.logs') }}
                </h3>
                <div ref="logsContainer" role="log" :aria-label="$t('modLoaderTab.labels.logs')"
                    class="flex-1 flex flex-col text-text-secondary overflow-y-auto bg-surface-input p-3 border border-border-default rounded-lg max-h-56 min-h-24 wrap-anywhere"
                    :class="{ 'items-center justify-center': logs.length === 0 }">
                    <template v-if="logs.length === 0">
                        <div class="text-xs font-mono text-text-secondary italic text-center py-2">
                            {{ $t('modLoaderTab.messages.noLogsYet') }}
                        </div>
                    </template>
                    <template v-else>
                        <div v-for="(log, index) in logs" :key="index" class="text-xs font-mono flex gap-1.5">
                            <span class="text-text-secondary/60 shrink-0">{{ new Date(log.timestamp).toLocaleTimeString()
                            }}</span>
                            <span class="shrink-0" :class="{
                                'text-success': log.level === 'success',
                                'text-info': log.level === 'info',
                                'text-warning': log.level === 'warn',
                                'text-error': log.level === 'error',
                            }">{{ log.level.toUpperCase() }}</span>
                            <span class="text-text-secondary/80 shrink-0">[{{ log.scope }}]</span>
                            <span>{{ log.message }}</span>
                        </div>
                    </template>
                </div>
            </div>

        </div>
    </div>
</template>
