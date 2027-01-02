<script setup lang="ts">
import { AlertTriangle, CheckCircle2, Folder, SquareArrowOutUpRight, X } from '@lucide/vue'
import { computed, reactive, watch } from 'vue'
import { TabPanel } from '@headlessui/vue'
import { useI18n } from 'vue-i18n'
import { open } from '@tauri-apps/plugin-dialog'
import { openDirectory } from '../../../utils/openDirectory'

import { DebugModeConfig, DebugPluginKey, useSettingsStore } from '../../../stores/settings'
import { useGameStore } from '../../../stores/game'
import { useNotificationStore } from '../../../stores/notification'
import { useLoggingStore } from '../../../stores/logging'
import { useModder } from '../../../composables/useModder'
import { useGluRing } from '../../../composables/useGluRing'

import Section from '../Section.vue'
import Checkbox from '../../../components/common/Checkbox.vue'
import Input from '../../../components/common/Input.vue'
import Button from '../../../components/common/Button.vue'

const { t } = useI18n()
const settingsStore = useSettingsStore()
const gameStore = useGameStore()
const notificationStore = useNotificationStore()
const { logError, logInfo, logWarning } = useLoggingStore()
const { refreshModder } = useModder()
const { refreshGluRing } = useGluRing()

interface PluginMeta {
    key: DebugPluginKey
    label: string
    descriptionKey: string
    repoHintKey: string
    launchCommand: string
}

const plugins: PluginMeta[] = [
    {
        key: 'modPreview',
        label: 'BD2ModPreview',
        descriptionKey: 'settingsTab.advanced.sections.debugMode.plugins.modPreview.description',
        repoHintKey: 'settingsTab.advanced.sections.debugMode.plugins.modPreview.repoHint',
        launchCommand: 'tauri dev',
    },
    {
        key: 'modder',
        label: 'BD Modder',
        descriptionKey: 'settingsTab.advanced.sections.debugMode.plugins.modder.description',
        repoHintKey: 'settingsTab.advanced.sections.debugMode.plugins.modder.repoHint',
        launchCommand: 'node scripts/launch.cjs',
    },
    {
        key: 'gluring',
        label: 'BD2GluRing',
        descriptionKey: 'settingsTab.advanced.sections.debugMode.plugins.gluring.description',
        repoHintKey: 'settingsTab.advanced.sections.debugMode.plugins.gluring.repoHint',
        launchCommand: 'node gluring.mjs --open',
    },
]

const debugMode = computed<DebugModeConfig>(() => ({
    enabled: settingsStore.settings.debugMode?.enabled ?? false,
    modPreview: {
        enabled: settingsStore.settings.debugMode?.modPreview?.enabled ?? false,
        repoPath: settingsStore.settings.debugMode?.modPreview?.repoPath ?? null,
    },
    modder: {
        enabled: settingsStore.settings.debugMode?.modder?.enabled ?? false,
        repoPath: settingsStore.settings.debugMode?.modder?.repoPath ?? null,
    },
    gluring: {
        enabled: settingsStore.settings.debugMode?.gluring?.enabled ?? false,
        repoPath: settingsStore.settings.debugMode?.gluring?.repoPath ?? null,
    },
}))

const repoValid = reactive<Record<DebugPluginKey, boolean | null>>({
    modPreview: null,
    modder: null,
    gluring: null,
})

async function refreshRepoValidity() {
    for (const plugin of plugins) {
        const path = debugMode.value[plugin.key].repoPath?.trim()
        if (!path) {
            repoValid[plugin.key] = null
            continue
        }
        try {
            repoValid[plugin.key] = await settingsStore.validatePluginRepoPath(plugin.key, path)
        } catch (error) {
            logError(`Failed to validate ${plugin.label} repo path:`, error)
            repoValid[plugin.key] = false
        }
    }
}

watch(
    () => [
        debugMode.value.enabled,
        debugMode.value.modPreview.enabled,
        debugMode.value.modPreview.repoPath,
        debugMode.value.modder.enabled,
        debugMode.value.modder.repoPath,
        debugMode.value.gluring.enabled,
        debugMode.value.gluring.repoPath,
    ],
    () => {
        void refreshRepoValidity()
    },
    { immediate: true }
)

async function saveDebugMode(next: DebugModeConfig) {
    try {
        await settingsStore.saveSettings({ debugMode: next })
        await Promise.all([
            gameStore.refreshPluginStatuses(),
            refreshModder(),
            refreshGluRing(),
        ])
    } catch (error) {
        logError('Failed to save debug mode settings:', error)
        notificationStore.add({
            type: 'error',
            title: t('settingsTab.advanced.sections.debugMode.title'),
            message: String(error),
            duration: 5000,
        })
    }
}

async function onDebugModeToggle(enabled: boolean) {
    const next: DebugModeConfig = {
        ...debugMode.value,
        enabled,
    }
    await saveDebugMode(next)
    logInfo(`Debug mode ${enabled ? 'enabled' : 'disabled'}`)
}

async function onPluginDevToggle(key: DebugPluginKey, enabled: boolean) {
    const next: DebugModeConfig = {
        ...debugMode.value,
        [key]: {
            ...debugMode.value[key],
            enabled,
        },
    }
    await saveDebugMode(next)
    logInfo(`${key} developer mode ${enabled ? 'enabled' : 'disabled'}`)
}

async function handleBrowseRepo(plugin: PluginMeta) {
    const folder = await open({
        multiple: false,
        directory: true,
        defaultPath: debugMode.value[plugin.key].repoPath ?? undefined,
    })

    if (!folder || typeof folder !== 'string') return

    const isValid = await settingsStore.validatePluginRepoPath(plugin.key, folder)
    if (!isValid) {
        logWarning(`Selected ${plugin.label} repository path is invalid: ${folder}`)
        notificationStore.add({
            type: 'warn',
            title: t('settingsTab.advanced.sections.debugMode.notifications.invalidRepo.title'),
            message: t('settingsTab.advanced.sections.debugMode.notifications.invalidRepo.message', {
                plugin: plugin.label,
                path: folder,
            }),
            duration: 5000,
        })
        return
    }

    const next: DebugModeConfig = {
        ...debugMode.value,
        [plugin.key]: {
            ...debugMode.value[plugin.key],
            repoPath: folder,
        },
    }
    await saveDebugMode(next)
    logInfo(`${plugin.label} developer repo path set to ${folder}`)
    notificationStore.add({
        type: 'success',
        title: t('settingsTab.advanced.sections.debugMode.notifications.repoUpdated.title'),
        message: t('settingsTab.advanced.sections.debugMode.notifications.repoUpdated.message', {
            plugin: plugin.label,
            path: folder,
        }),
        duration: 3000,
    })
}

async function handleClearRepo(plugin: PluginMeta) {
    const next: DebugModeConfig = {
        ...debugMode.value,
        [plugin.key]: {
            ...debugMode.value[plugin.key],
            repoPath: null,
        },
    }
    await saveDebugMode(next)
}

async function handleOpenFolder(path: string | null | undefined) {
    if (!path || path.trim() === '') return
    try {
        await openDirectory(path)
    } catch (error) {
        logError('Failed to open repository folder:', error)
    }
}
</script>

<template>
    <TabPanel>
        <div class="flex flex-col gap-8">
            <Section :title="$t('settingsTab.advanced.sections.debugMode.title')">
                <div class="flex flex-col gap-4">
                    <div class="flex items-start gap-3">
                        <Checkbox
                            input-id="debug-mode-enabled"
                            :model-value="debugMode.enabled"
                            :label="$t('settingsTab.advanced.sections.debugMode.enable.label')"
                            :description="$t('settingsTab.advanced.sections.debugMode.enable.description')"
                            @update:model-value="onDebugModeToggle"
                        />
                    </div>

                    <div v-if="debugMode.enabled" class="flex flex-col gap-4">
                        <div
                            v-for="plugin in plugins"
                            :key="plugin.key"
                            class="flex flex-col gap-4 rounded-lg border border-border-subtle bg-surface-card p-4"
                        >
                            <div class="flex items-start justify-between gap-4">
                                <Checkbox
                                    :input-id="`debug-plugin-${plugin.key}`"
                                    :model-value="debugMode[plugin.key].enabled"
                                    :label="t('settingsTab.advanced.sections.debugMode.pluginToggleLabel', { plugin: plugin.label })"
                                    :description="$t(plugin.descriptionKey)"
                                    @update:model-value="onPluginDevToggle(plugin.key, $event)"
                                />
                                <span class="shrink-0 rounded border border-border-subtle bg-surface-panel px-2 py-0.5 font-mono text-xs text-text-secondary">
                                    {{ plugin.launchCommand }}
                                </span>
                            </div>

                            <div v-if="debugMode[plugin.key].enabled" class="flex flex-col gap-2">
                                <div class="grid grid-cols-3 items-center gap-4">
                                    <div class="flex flex-col gap-0.5">
                                        <label class="text-sm font-medium text-text-primary">
                                            {{ $t('settingsTab.advanced.sections.debugMode.repoPath.label') }}
                                            <span class="text-error">*</span>
                                        </label>
                                        <p class="text-xs text-text-secondary">
                                            {{ $t(plugin.repoHintKey) }}
                                        </p>
                                    </div>
                                    <div class="col-span-2 flex min-w-0 items-center gap-2">
                                        <Input
                                            class="w-full min-w-32"
                                            :model-value="debugMode[plugin.key].repoPath ?? ''"
                                            :placeholder="$t('settingsTab.advanced.sections.debugMode.repoPath.placeholder')"
                                            readonly
                                        />
                                        <Button
                                            :label="$t('common.actions.browse')"
                                            :icon="Folder"
                                            class="whitespace-nowrap min-w-32"
                                            @click="handleBrowseRepo(plugin)"
                                        />
                                        <Button
                                            :icon="SquareArrowOutUpRight"
                                            :tooltip="$t('common.actions.openFolder')"
                                            :disabled="!debugMode[plugin.key].repoPath"
                                            @click="handleOpenFolder(debugMode[plugin.key].repoPath)"
                                        />
                                        <Button
                                            v-if="debugMode[plugin.key].repoPath"
                                            :icon="X"
                                            :tooltip="$t('settingsTab.advanced.sections.debugMode.repoPath.clear')"
                                            @click="handleClearRepo(plugin)"
                                        />
                                    </div>
                                </div>

                                <div class="grid grid-cols-3 gap-4">
                                    <div class="col-start-2 col-span-2">
                                        <p
                                            v-if="!debugMode[plugin.key].repoPath"
                                            class="flex items-center gap-1.5 text-xs text-warning"
                                        >
                                            <AlertTriangle class="h-3.5 w-3.5 shrink-0" />
                                            {{ $t('settingsTab.advanced.sections.debugMode.status.missingRepo') }}
                                        </p>
                                        <p
                                            v-else-if="repoValid[plugin.key] === false"
                                            class="flex items-center gap-1.5 text-xs text-error"
                                        >
                                            <AlertTriangle class="h-3.5 w-3.5 shrink-0" />
                                            {{ $t('settingsTab.advanced.sections.debugMode.status.invalidRepo', { plugin: plugin.label }) }}
                                        </p>
                                        <p
                                            v-else-if="repoValid[plugin.key] === true"
                                            class="flex items-center gap-1.5 text-xs text-success"
                                        >
                                            <CheckCircle2 class="h-3.5 w-3.5 shrink-0" />
                                            {{ $t('settingsTab.advanced.sections.debugMode.status.ready') }}
                                        </p>
                                    </div>
                                </div>
                            </div>
                        </div>
                    </div>
                </div>
            </Section>
        </div>
    </TabPanel>
</template>
