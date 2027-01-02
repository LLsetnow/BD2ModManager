<script
  setup
  lang="ts"
>
import { computed, onMounted, ref, watch } from 'vue'
import { TabPanel } from '@headlessui/vue'
import { AlertCircle, Bell, CheckCircle2, Download, ExternalLink, FolderOpen, Play, RefreshCw, Trash2 } from '@lucide/vue'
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
import { open } from '@tauri-apps/plugin-dialog'
import { openUrl } from '@tauri-apps/plugin-opener'
import { GLURING_RELEASES_URL, useGluRing } from '../../../composables/useGluRing'
import { useConfirm } from '../../../plugins/ConfirmService'
import GameUpdateSection from './components/GameUpdateSection.vue'


const notificationStore = useNotificationStore()
const confirm = useConfirm()
const gluring = useGluRing()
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
  { key: 'autoUpdateGluRing', name: t('sidebar.tabs.gluring'), description: t('modLoaderTab.descriptions.gluring') },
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

const gluringDevMode = computed(() => Boolean(settings.value.debugMode?.enabled && settings.value.debugMode?.gluring?.enabled))
const gluringStatus = computed(() => {
  if (gluringDevMode.value) return t('modLoaderTab.confirmations.removeTool.developerMode')
  if (gluring.error.value) return gluring.error.value
  if (gluring.checking.value) return t('settingsTab.updates.status.checking')
  if (gluring.busy.value) {
    return gluring.progress.value === null
      ? t('settingsTab.updates.status.downloading')
      : t('settingsTab.updates.status.downloadProgress', { percent: gluring.progress.value })
  }
  if (gluring.availableVersion.value) {
    return t('settingsTab.updates.sections.updates.status.updateAvailable', { version: gluring.availableVersion.value })
  }
  if (gluring.installed.value) return t('settingsTab.updates.status.upToDate')
  return t('settingsTab.updates.gluring.notInstalled')
})

onMounted(() => {
  void gluring.refreshGluRing()
})

async function downloadGluRingFromGithub() {
  const ok = await gluring.installGluRing(false)
  if (ok) {
    notificationStore.add({
      type: 'success',
      title: t('sidebar.tabs.gluring'),
      message: t('settingsTab.updates.gluring.installSuccess'),
      duration: 4000,
    })
  }
}

async function selectLocalGluRingFile() {
  if (gluring.busy.value || gluringDevMode.value) return
  const selected = await open({
    title: t('modLoaderTab.fileDialog.gluringTitle'),
    multiple: false,
    filters: [{ name: t('modLoaderTab.fileDialog.gluringFilter'), extensions: ['exe', 'zip'] }],
  })
  if (selected && typeof selected === 'string') {
    const ok = await gluring.installGluRingFromFile(selected)
    if (ok) {
      notificationStore.add({
        type: 'success',
        title: t('sidebar.tabs.gluring'),
        message: t('settingsTab.updates.gluring.installSuccess'),
        duration: 4000,
      })
    }
  }
}

async function removeGluRing() {
  if (gluring.busy.value || gluringDevMode.value) return
  const result = await confirm.confirm({
    title: t('modLoaderTab.confirmations.removeTool.title', { name: t('sidebar.tabs.gluring') }),
    message: t('modLoaderTab.confirmations.removeTool.message', { name: t('sidebar.tabs.gluring') }),
    acceptButton: { label: t('modLoaderTab.actions.remove') },
    rejectButton: { label: t('common.actions.cancel') },
  })
  if (result.confirmed) {
    await gluring.uninstallGluRing()
  }
}

async function launchGluRingFromSettings() {
  try {
    await gluring.launchGluRing()
  } catch (error) {
    notificationStore.add({
      type: 'error',
      title: t('sidebar.tabs.gluring'),
      message: getErrorMessage(t, error),
      duration: 5000,
    })
  }
}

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
        id="bd2-gluring"
        :title="$t('settingsTab.updates.gluring.title')"
        :description="$t('settingsTab.updates.gluring.description')"
      >
        <div class="rounded-lg border border-border-subtle bg-surface-card p-4 flex flex-col gap-3">
          <div class="flex flex-wrap items-center justify-between gap-3">
            <div class="min-w-0 flex-1">
              <div class="flex items-center gap-2">
                <Bell class="h-4 w-4 text-accent shrink-0" />
                <span class="text-sm font-semibold text-text-primary">{{ $t('sidebar.tabs.gluring') }} (BD2GluRing)</span>
                <span
                  v-if="gluring.installed.value && gluring.version.value"
                  class="rounded border border-border-subtle bg-surface-panel px-2 py-0.5 font-mono text-xs text-text-secondary"
                >
                  v{{ gluring.version.value }}
                </span>
              </div>
              <p
                class="mt-1.5 flex items-center gap-1.5 text-xs wrap-break-word"
                :class="gluring.error.value ? 'text-error' : gluring.availableVersion.value ? 'text-accent' : 'text-text-secondary'"
              >
                <AlertCircle v-if="gluring.error.value" class="h-3.5 w-3.5 shrink-0" />
                <Download v-else-if="gluring.availableVersion.value" class="h-3.5 w-3.5 shrink-0" />
                <RefreshCw v-else-if="gluring.busy.value || gluring.checking.value" class="h-3.5 w-3.5 shrink-0 animate-spin" />
                <CheckCircle2 v-else-if="gluring.installed.value" class="h-3.5 w-3.5 shrink-0 text-success" />
                <span>{{ gluringStatus }}</span>
              </p>
              <div
                v-if="gluring.busy.value && gluring.progress.value !== null"
                class="mt-2 h-1.5 w-full max-w-xs overflow-hidden rounded-full bg-border-default"
                role="progressbar"
                :aria-valuenow="gluring.progress.value"
                aria-valuemin="0"
                aria-valuemax="100"
              >
                <div class="h-full rounded-full bg-accent transition-all duration-150" :style="{ width: `${gluring.progress.value}%` }" />
              </div>
            </div>

            <div class="flex flex-wrap items-center gap-2 shrink-0">
              <Button
                v-if="gluring.installed.value"
                variant="primary"
                :icon="Play"
                :disabled="gluring.busy.value"
                :label="$t('settingsTab.updates.gluring.actions.launch')"
                @click="launchGluRingFromSettings"
              />
              <Button
                v-if="!gluringDevMode"
                :variant="gluring.installed.value && !gluring.availableVersion.value ? 'default' : 'primary'"
                :icon="gluring.installed.value && !gluring.availableVersion.value ? RefreshCw : Download"
                :icon-class="{ 'animate-spin': gluring.busy.value || gluring.checking.value }"
                :disabled="gluring.busy.value || gluring.checking.value"
                :label="gluring.installed.value
                  ? (gluring.availableVersion.value ? $t('settingsTab.updates.downloadAndInstall') : $t('settingsTab.updates.sections.updates.actions.checkForUpdates'))
                  : $t('settingsTab.updates.gluring.actions.downloadGithub')"
                @click="gluring.installed.value && !gluring.availableVersion.value ? gluring.checkForGluRingUpdate() : downloadGluRingFromGithub()"
              />
              <Button
                v-if="!gluringDevMode"
                variant="default"
                :icon="FolderOpen"
                :disabled="gluring.busy.value"
                :label="$t('settingsTab.updates.gluring.actions.installLocal')"
                @click="selectLocalGluRingFile"
              />
              <Button
                variant="default"
                :icon="ExternalLink"
                :label="$t('modLoaderTab.modals.installFromGithub.actions.openReleasesPage')"
                @click="openUrl(GLURING_RELEASES_URL)"
              />
              <Button
                v-if="gluring.installed.value && !gluringDevMode"
                variant="default"
                :icon="Trash2"
                :disabled="gluring.busy.value"
                :label="$t('modLoaderTab.actions.remove')"
                @click="removeGluRing"
              />
            </div>
          </div>
          <p class="text-xs text-text-secondary">
            {{ $t('settingsTab.updates.gluring.methodsHint') }}
          </p>
        </div>
      </Section>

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
