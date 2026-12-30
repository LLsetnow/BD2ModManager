<script setup lang="ts">
import { TriangleAlert, Upload, Trash2 } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import Button from '../../components/common/Button.vue'
import Tooltip from '../../components/common/Tooltip.vue'
import { computed } from 'vue';
import { PluginState, Status } from './types';
import GithubIcon from '../../components/icons/GithubIcon.vue';
import { openUrl } from '@tauri-apps/plugin-opener';

const props = defineProps<{
    label: string
    description: string
    state: PluginState
    statusText?: string
    managed?: boolean
    disabled?: boolean
    showGithub?: boolean
    githubOnly?: boolean
    requiresBepInEx?: boolean
    bepInExInstalled?: boolean
}>()

const emit = defineEmits<{
    install: []
    installFromGithub: []
    remove: []
}>()

const { t } = useI18n()

function getStatusMessage(status: Status) {
    switch (status) {
        case Status.Unavailable: return t("modLoaderTab.status.unavailable")
        case Status.Installed: return t("modLoaderTab.status.installed")
        case Status.InstalledButOutdated: return t(props.managed ? "common.plugin.updateAvailable" : "modLoaderTab.status.installedButOutdated")
        case Status.NotInstalled: return t("modLoaderTab.status.notInstalled")
        case Status.BepInExMissing: return t("modLoaderTab.status.bepinexMissing")
        default: return status
    }
}

const versionLabel = computed(() => props.state.version)
const statusLabel = computed(() => props.state.status === Status.Unavailable
    ? getStatusMessage(Status.Unavailable) : props.statusText ?? getStatusMessage(props.state.status))
const statusColor = computed(() => {
    if (props.state.status === Status.Installed) return 'text-success'
    if (props.state.status === Status.NotInstalled) return 'text-text-secondary'
    return 'text-warning'
})

function isInstalled(status: Status) {
    return status === Status.Installed || status === Status.InstalledButOutdated
}

const canInstall = computed(() =>
    props.state.status === Status.NotInstalled &&
    (!props.requiresBepInEx || props.bepInExInstalled)
)

const cantRemoveReason = computed(() =>
    props.state.canRemove?.type === 'No'
        ? t(`modLoaderTab.canRemoveReasons.${props.state.canRemove.reason}`, { name: props.label })
        : null
)
// [TODO] make it more generic, so we can add other actions in the future, like "update" or "reinstall"
// like: <ComponentRow :actions="[{ label: 'Install', icon: Upload, onClick: () => emit('install') }, { label: 'Remove', icon: Trash2, onClick: () => emit('remove') }]"/>
</script>

<template>
    <div
        class="component-row grid grid-cols-[minmax(0,1fr)_auto] xl:grid-cols-[minmax(0,1fr)_6rem_8rem_18rem] min-[90rem]:grid-cols-[minmax(0,1fr)_6rem_8rem_26rem] gap-3 items-center py-3 border-t border-border-default">
        <div class="min-w-0">
            <div class="flex flex-wrap items-center gap-x-2 gap-y-1 mb-1">
                <TriangleAlert v-if="state.status === Status.BepInExMissing" class="w-4 h-4 text-warning" />
                <span class="text-sm font-semibold text-text-primary">{{ label }}</span>
                <span v-if="versionLabel" class="xl:hidden text-xs tabular-nums text-text-secondary">
                    {{ `v${versionLabel}` }}
                </span>
                <span class="component-status xl:hidden" :class="statusColor">{{ statusLabel }}</span>
            </div>
            <p class="text-xs text-text-secondary wrap-anywhere" :title="description">{{ description }}</p>
        </div>

        <span class="hidden xl:inline text-sm tabular-nums" :class="state.version ? 'text-text-primary' : 'text-text-secondary'">
            {{ versionLabel ?? '-' }}
        </span>

        <div class="hidden xl:flex items-center gap-1">
            <span class="component-status" :class="statusColor">{{ statusLabel }}</span>
        </div>

        <div class="flex flex-wrap gap-1 justify-end items-center">
            <template v-if="label == 'BrownDustX'">
                <Button v-if="!canInstall" variant="text" label="GitHub" :icon="GithubIcon" label-class="hidden min-[90rem]:inline"
                    @click="openUrl('https://github.com/LLsetnow/BrownDustPlugin/releases')" />
            </template>
            <slot v-if="$slots.actions" name="actions" />
            <template v-else-if="canInstall">
                <Button v-if="showGithub" variant="text" :label="$t('modLoaderTab.actions.installFromGithub')"
                    :aria-label="$t('modLoaderTab.actions.installFromGithub')"
                    :icon="GithubIcon" label-class="hidden min-[90rem]:inline" :disabled="disabled"
                    @click="emit('installFromGithub')" />
                <Button v-if="!githubOnly" variant="text" :label="$t('modLoaderTab.actions.selectFile')" :icon="Upload"
                    label-class="hidden min-[90rem]:inline" :disabled="disabled" @click="emit('install')" />
            </template>

            <template v-else-if="isInstalled(state.status)">
                <slot name="installed-actions" />
                <Tooltip v-if="cantRemoveReason" class="inline-flex" :text="cantRemoveReason">
                    <Button variant="text" :label="$t('modLoaderTab.actions.remove')" :icon="Trash2"
                        :aria-label="$t('modLoaderTab.actions.remove')"
                        label-class="hidden min-[90rem]:inline" :disabled="disabled || state.canRemove?.type === 'No'"
                        @click="emit('remove')" />
                </Tooltip>
                <Button v-else variant="text" :label="$t('modLoaderTab.actions.remove')" :icon="Trash2"
                    :aria-label="$t('modLoaderTab.actions.remove')"
                    label-class="hidden min-[90rem]:inline" :disabled="disabled" @click="emit('remove')" />
            </template>
        </div>
    </div>
</template>
