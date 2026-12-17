<script
  setup
  lang="ts"
>
import { computed, ref, watch } from 'vue'
import { TabPanel } from '@headlessui/vue'
import { AlertCircle, CheckCircle2, Download, RefreshCw } from '@lucide/vue'
import { useI18n } from 'vue-i18n'

import { useSettingsStore } from '../../../stores/settings'
import { useNotificationStore } from '../../../stores/notification.ts'
import { AppUpdateAvailable, UpdateStatus, useUpdater } from '../../../composables/useUpdater.ts'

import { version } from '../../../../package.json'
import { usePortable } from '../../../composables/usePortable'
import { globalModals } from '../../../composables/useGlobalModals'
import { getErrorMessage } from '../../../utils/errors'

import Section from '../Section.vue'
import Checkbox from '../../../components/common/Checkbox.vue'
import ToggleSwitch from '../../../components/common/ToggleSwitch.vue'
import Button from '../../../components/common/Button.vue'
import GameUpdateSection from './components/GameUpdateSection.vue'


const notificationStore = useNotificationStore()
const settingsStore = useSettingsStore()
const { t } = useI18n()

const {
  appUpdate,
  checkForAppUpdate,
  downloadAppUpdate,
  installAppUpdate,
} = useUpdater()

const shouldDisable = computed(() => {
  return appUpdate.value?.status === UpdateStatus.CheckingForUpdates
    || appUpdate.value?.status === UpdateStatus.Downloading
    || appUpdate.value?.status === UpdateStatus.Downloaded
    || appUpdate.value?.status === UpdateStatus.Installing
})

const settings = computed(() => settingsStore.settings)
const automaticUpdates = computed(() => [
  { key: 'autoUpdateBrownDustX', name: 'BrownDustX', description: t('modLoaderTab.descriptions.browndustx') },
  { key: 'autoUpdateDating', name: t('sidebar.tabs.interactions'), description: t('modLoaderTab.descriptions.datingInteractions') },
  { key: 'autoUpdateSkins', name: t('modLoaderTab.labels.costumeSkins'), description: t('modLoaderTab.descriptions.costumeSkins') },
  { key: 'autoUpdateModPreview', name: 'BD2ModPreview', description: t('modLoaderTab.descriptions.modPreview') },
  { key: 'autoUpdateModder', name: 'BD Modder', description: t('modLoaderTab.descriptions.modder') },
] as const)

const { isPortable } = usePortable()
const appUpdateError = ref<string | null>(null)
const appProgress = computed(() => appUpdate.value?.status === UpdateStatus.Downloading && appUpdate.value.progress.total
  ? Math.min(100, Math.round(appUpdate.value.progress.downloaded / appUpdate.value.progress.total * 100))
  : null)

const appStatus = computed(() => {
  if (appUpdateError.value) return appUpdateError.value
  switch (appUpdate.value?.status) {
    case UpdateStatus.CheckingForUpdates: return t('settingsTab.updates.status.checking')
    case UpdateStatus.UpdateAvailable: return t('settingsTab.updates.sections.updates.status.updateAvailable', { version: appUpdate.value.update.versionAvailable })
    case UpdateStatus.Downloading: return appProgress.value === null ? t('settingsTab.updates.status.downloading') : t('settingsTab.updates.status.downloadProgress', { percent: appProgress.value })
    case UpdateStatus.Downloaded:
    case UpdateStatus.Installing: return t('settingsTab.updates.status.installing')
    case UpdateStatus.Failed: return appUpdate.value.error
    default: return t('settingsTab.updates.status.upToDate')
  }
})

async function updateApp() {
  appUpdateError.value = null
  if (isPortable.value || (appUpdate.value?.status === UpdateStatus.UpdateAvailable && appUpdate.value.update.downloadUrl)) {
    if (appUpdate.value?.status === UpdateStatus.UpdateAvailable) {
      globalModals.updateAvailable.showModal(appUpdate.value.update as AppUpdateAvailable)
    }
    return
  }
  let installing = appUpdate.value?.status === UpdateStatus.Downloaded
  try {
    if (!installing) await downloadAppUpdate()
    installing = true
    await installAppUpdate()
  } catch (error) {
    appUpdateError.value = getErrorMessage(t, error)
    notificationStore.add({
      type: 'error',
      title: t(installing ? 'app.notifications.appUpdate.installFailed.title' : 'app.notifications.appUpdate.downloadFailed.title'),
      message: appUpdateError.value,
      duration: 5000,
    })
  }
}

watch(appUpdate, () => { appUpdateError.value = null }, { flush: 'sync' })

async function onCheckForAppUpdates(value: boolean) {
  await settingsStore.saveSettings({ checkForAppUpdates: value })

  if (value) {
    checkForAppUpdate()
  }
}

</script>

<template>
  <TabPanel>
    <div class="flex flex-col gap-8">
      <Section :title="$t('settingsTab.updates.sections.updates.title')">
        <div class="flex flex-col gap-4">
          <div class="rounded-lg border border-border-subtle bg-surface-card p-4">
            <div class="flex flex-wrap items-center justify-between gap-4">
              <div class="min-w-0 flex-1">
                <div class="flex items-center gap-2">
                  <span class="text-sm font-semibold text-text-primary">BD2ModManager</span>
                  <span class="rounded border border-border-subtle bg-surface-panel px-2 py-0.5 font-mono text-xs text-text-secondary">
                    v{{ version }}
                  </span>
                </div>
                <p class="mt-1.5 flex items-center gap-1.5 text-xs wrap-break-word"
                  :class="appUpdateError || appUpdate?.status === UpdateStatus.Failed ? 'text-error' : appUpdate?.status === UpdateStatus.UpdateAvailable ? 'text-accent' : 'text-text-secondary'">
                  <AlertCircle v-if="appUpdateError || appUpdate?.status === UpdateStatus.Failed" class="h-3.5 w-3.5 shrink-0" />
                  <Download v-else-if="appUpdate?.status === UpdateStatus.UpdateAvailable" class="h-3.5 w-3.5 shrink-0" />
                  <RefreshCw v-else-if="shouldDisable" class="h-3.5 w-3.5 shrink-0 animate-spin" />
                  <CheckCircle2 v-else class="h-3.5 w-3.5 shrink-0 text-success" />
                  <span>{{ appStatus }}</span>
                </p>
                <div v-if="appUpdate?.status === UpdateStatus.Downloading && appProgress !== null"
                  class="mt-2.5 h-1.5 w-full max-w-xs overflow-hidden rounded-full bg-border-default" role="progressbar" :aria-label="appStatus"
                  :aria-valuenow="appProgress" aria-valuemin="0" aria-valuemax="100">
                  <div class="h-full rounded-full bg-accent transition-all duration-150" :style="{ width: `${appProgress}%` }" />
                </div>
              </div>

              <div class="shrink-0">
                <Button v-if="appUpdateError" variant="default" :icon="RefreshCw"
                  :label="$t('app.notifications.modPreviewUpdate.retry')" @click="updateApp" />
                <Button v-else-if="appUpdate?.status === UpdateStatus.UpdateAvailable" variant="primary" :icon="Download"
                  :label="$t('settingsTab.updates.downloadAndInstall')" @click="updateApp" />
                <Button v-else variant="default" :icon="RefreshCw"
                  :icon-class="{ 'animate-spin': shouldDisable }" :disabled="shouldDisable"
                  :label="appUpdate?.status === UpdateStatus.CheckingForUpdates ? $t('settingsTab.updates.sections.updates.actions.checkingForUpdates') : appUpdate?.status === UpdateStatus.Downloading ? $t('settingsTab.updates.status.downloading') : appUpdate?.status === UpdateStatus.Downloaded || appUpdate?.status === UpdateStatus.Installing ? $t('settingsTab.updates.status.installing') : appUpdate?.status === UpdateStatus.Failed ? $t('app.notifications.modPreviewUpdate.retry') : $t('settingsTab.updates.sections.updates.actions.checkForUpdates')"
                  @click="checkForAppUpdate" />
              </div>
            </div>
          </div>

          <div class="flex items-start gap-3">
            <Checkbox inputId="checkForAppUpdates" :model-value="settings.checkForAppUpdates"
              @update:model-value="onCheckForAppUpdates"
              :label="$t('settingsTab.updates.sections.updates.autoCheckForUpdates.label')"
              :description="$t('settingsTab.updates.sections.updates.autoCheckForUpdates.description')" />
          </div>
        </div>
      </Section>

      <GameUpdateSection />

      <Section
        :title="$t('settingsTab.updates.automaticComponents.title')"
        :description="$t('settingsTab.updates.automaticComponents.description')"
      >
        <div class="overflow-hidden rounded-lg border border-border-subtle bg-surface-card divide-y divide-border-subtle">
          <div
            v-for="component in automaticUpdates"
            :key="component.key"
            class="flex items-center justify-between gap-4 px-4 py-3 transition-colors hover:bg-state-hover/40"
          >
            <div class="min-w-0 flex-1">
              <p class="text-sm font-medium text-text-primary">{{ component.name }}</p>
              <p class="mt-0.5 text-xs text-text-secondary">{{ component.description }}</p>
            </div>
            <ToggleSwitch
              :model-value="settings[component.key]"
              :label="component.name"
              @update:model-value="settingsStore.saveSettings({ [component.key]: $event })"
            />
          </div>
        </div>
      </Section>
    </div>
  </TabPanel>
</template>
