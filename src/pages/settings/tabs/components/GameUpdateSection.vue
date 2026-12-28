<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import {
  AlertCircle,
  AlertTriangle,
  CheckCircle2,
  Download,
  HardDriveDownload,
  RefreshCw,
  X,
} from '@lucide/vue'
import { useI18n } from 'vue-i18n'

import CacheLocation from './CacheLocation.vue'
import Section from '../../Section.vue'
import Button from '../../../../components/common/Button.vue'
import Select from '../../../../components/common/Select.vue'
import { useGameStore } from '../../../../stores/game'
import { useNotificationStore } from '../../../../stores/notification'
import {
  formatGameUpdaterError,
  type GameChannel,
  type GameVoiceOption,
  useGameUpdater,
} from '../../../../composables/useGameUpdater'

const { t } = useI18n()
const gameStore = useGameStore()
const notificationStore = useNotificationStore()

const {
  channel,
  voice,
  jobs,
  stage,
  checkResult,
  lastClientResult,
  error,
  progress,
  isBusy: updaterBusy,
  setChannel,
  checkForGameUpdate,
  runClientUpdate,
  runResourcesUpdate,
  cancelGameUpdate,
} = useGameUpdater()

const cacheBusy = ref(false)
const isBusy = computed(() => updaterBusy.value || cacheBusy.value)

const channelOptions = computed(() => [
  { label: t('settingsTab.updates.gameUpdater.channels.pc'), value: 'pc' },
  { label: t('settingsTab.updates.gameUpdater.channels.pc2'), value: 'pc2' },
  { label: t('settingsTab.updates.gameUpdater.channels.gpg'), value: 'gpg' },
])

const voiceOptions = computed(() => [
  { label: t('settingsTab.updates.gameUpdater.voices.auto'), value: 'auto' },
  { label: t('settingsTab.updates.gameUpdater.voices.jp'), value: 'jp' },
  { label: t('settingsTab.updates.gameUpdater.voices.kr'), value: 'kr' },
  { label: t('settingsTab.updates.gameUpdater.voices.all'), value: 'all' },
])

const jobsOptions = computed(() => [
  { label: '4', value: '4' },
  { label: '8', value: '8' },
  { label: '12', value: '12' },
  { label: '16', value: '16' },
  { label: '24', value: '24' },
])

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  const units = ['KiB', 'MiB', 'GiB']
  let value = bytes / 1024
  let idx = 0
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024
    idx += 1
  }
  return `${value.toFixed(idx >= 2 ? 2 : 1)} ${units[idx]}`
}

function formatSpeed(bytesPerSec: number): string {
  if (!Number.isFinite(bytesPerSec) || bytesPerSec <= 0) return '0.0 MiB/s'
  return `${(bytesPerSec / (1024 * 1024)).toFixed(1)} MiB/s`
}

const clientInfo = computed(() => checkResult.value?.client ?? null)
const resourcesInfo = computed(() => checkResult.value?.resources ?? null)
const resourcesError = computed(() => checkResult.value?.resourcesError ?? null)

const isClientBusy = computed(
  () =>
    stage.value === 'downloadingClient'
    || stage.value === 'verifyingClient'
    || stage.value === 'applyingClient',
)

const isResourcesBusy = computed(
  () =>
    stage.value === 'downloadingResources'
    || stage.value === 'verifyingResources',
)

const clientProgressPercent = computed(() => {
  if (stage.value !== 'downloadingClient' || !progress.value.totalBytes) return null
  return Math.min(100, Math.round((progress.value.downloadedBytes / progress.value.totalBytes) * 100))
})

const resourcesProgressPercent = computed(() => {
  if (stage.value !== 'downloadingResources') return null
  if (progress.value.totalBytes > 0) {
    return Math.min(100, Math.round((progress.value.downloadedBytes / progress.value.totalBytes) * 100))
  }
  if (progress.value.totalBundles > 0) {
    return Math.min(100, Math.round((progress.value.completedBundles / progress.value.totalBundles) * 100))
  }
  return null
})

const clientStatusText = computed(() => {
  if (stage.value === 'checking') return t('settingsTab.updates.status.checking')
  if (stage.value === 'downloadingClient') {
    return t('settingsTab.updates.gameUpdater.client.downloadingDetail', {
      downloaded: formatBytes(progress.value.downloadedBytes),
      total: formatBytes(progress.value.totalBytes),
      speed: formatSpeed(progress.value.speedBytesPerSec),
    })
  }
  if (stage.value === 'verifyingClient') return t('settingsTab.updates.gameUpdater.client.verifying')
  if (stage.value === 'applyingClient') return t('settingsTab.updates.gameUpdater.client.applying')
  if (stage.value === 'cancelling') return t('settingsTab.updates.gameUpdater.cancelling')
  if (error.value) return formatGameUpdaterError(error.value, t)
  if (!clientInfo.value) return t('settingsTab.updates.gameUpdater.client.notChecked')
  if (clientInfo.value.updateAvailable) {
    return t('settingsTab.updates.gameUpdater.client.updateAvailable', {
      build: clientInfo.value.officialBuild,
      size: formatBytes(clientInfo.value.packageSizeBytes),
    })
  }
  return t('settingsTab.updates.gameUpdater.client.upToDate', {
    build: clientInfo.value.installedBuild,
  })
})

const resourcesStatusText = computed(() => {
  if (stage.value === 'checking') return t('settingsTab.updates.status.checking')
  if (stage.value === 'verifyingResources') return t('settingsTab.updates.gameUpdater.resources.verifying')
  if (stage.value === 'downloadingResources') {
    return t('settingsTab.updates.gameUpdater.resources.downloadingDetail', {
      completed: progress.value.completedBundles,
      total: progress.value.totalBundles,
      downloaded: formatBytes(progress.value.downloadedBytes),
      totalSize: formatBytes(progress.value.totalBytes),
      speed: formatSpeed(progress.value.speedBytesPerSec),
    })
  }
  if (resourcesError.value) return formatGameUpdaterError(resourcesError.value, t)
  if (!resourcesInfo.value) return t('settingsTab.updates.gameUpdater.resources.notChecked')
  if (resourcesInfo.value.needsGameRefresh) {
    return t('settingsTab.updates.gameUpdater.resources.needsGameRefresh')
  }
  if (resourcesInfo.value.missingBundles > 0) {
    return t('settingsTab.updates.gameUpdater.resources.missingSummary', {
      missing: resourcesInfo.value.missingBundles,
      total: resourcesInfo.value.totalBundles,
      size: formatBytes(resourcesInfo.value.missingBytes),
    })
  }
  return t('settingsTab.updates.gameUpdater.resources.upToDate', {
    cached: resourcesInfo.value.cachedBundles,
    total: resourcesInfo.value.totalBundles,
  })
})

async function onCheck() {
  await checkForGameUpdate(true)
}

async function onUpdateClient() {
  const res = await runClientUpdate(true)
  if (res?.applied) {
    notificationStore.add({
      type: 'success',
      title: t('settingsTab.updates.gameUpdater.notifications.clientUpdatedTitle'),
      message: t('settingsTab.updates.gameUpdater.notifications.clientUpdatedMessage', {
        version: res.targetVersion,
        build: res.targetBuild,
      }),
      duration: 5000,
    })
  }
}

async function onDownloadResources() {
  const res = await runResourcesUpdate()
  if (res) {
    notificationStore.add({
      type: 'success',
      title: t('settingsTab.updates.gameUpdater.notifications.resourcesUpdatedTitle'),
      message: t('settingsTab.updates.gameUpdater.notifications.resourcesUpdatedMessage', {
        total: res.totalBundles,
      }),
      duration: 5000,
    })
  }
}

function onChannelChange(val: string) {
  if (channel.value === val) return
  setChannel(val as GameChannel)
  if (!isBusy.value) void checkForGameUpdate(true)
}

function onVoiceChange(val: string) {
  if (voice.value === val) return
  voice.value = val as GameVoiceOption
  if (!isBusy.value) void checkForGameUpdate(true)
}

function formatVoiceBadge(raw: string | null): string {
  if (raw === 'all') return 'jp + kr'
  return raw ?? ''
}

function onJobsChange(val: string) {
  jobs.value = val
}

onMounted(() => {
  if (!checkResult.value && !isBusy.value) {
    void checkForGameUpdate(true)
  }
})
</script>

<template>
  <Section
    :title="$t('settingsTab.updates.gameUpdater.title')"
    :description="$t('settingsTab.updates.gameUpdater.description')"
  >
    <div class="flex flex-col gap-4">
      <div
        v-if="gameStore.isGameRunning"
        class="flex items-center gap-2 rounded-lg border border-warning/40 bg-warning/10 px-3.5 py-2.5 text-xs text-warning"
      >
        <AlertTriangle class="h-4 w-4 shrink-0" />
        <span>{{ $t('settingsTab.updates.gameUpdater.gameRunningWarning') }}</span>
      </div>

      <!-- Client update card -->
      <div class="rounded-lg border border-border-subtle bg-surface-card p-4">
        <div class="flex flex-wrap items-center justify-between gap-4">
          <div class="min-w-0 flex-1">
            <div class="flex flex-wrap items-center gap-2">
              <span class="text-sm font-semibold text-text-primary">
                {{ $t('settingsTab.updates.gameUpdater.client.title') }}
              </span>
              <span
                v-if="clientInfo"
                class="rounded border border-border-subtle bg-surface-panel px-2 py-0.5 font-mono text-xs text-text-secondary"
              >
                v{{ clientInfo.installedVersion }} ({{ clientInfo.installedBuild }})
              </span>
            </div>

            <p
              class="mt-1.5 flex items-center gap-1.5 text-xs wrap-break-word"
              :class="error ? 'text-error' : clientInfo?.updateAvailable ? 'text-accent' : 'text-text-secondary'"
            >
              <AlertCircle v-if="error" class="h-3.5 w-3.5 shrink-0" />
              <Download v-else-if="clientInfo?.updateAvailable && !isClientBusy" class="h-3.5 w-3.5 shrink-0" />
              <RefreshCw v-else-if="stage === 'checking' || isClientBusy" class="h-3.5 w-3.5 shrink-0 animate-spin" />
              <CheckCircle2 v-else-if="clientInfo" class="h-3.5 w-3.5 shrink-0 text-success" />
              <span>{{ clientStatusText }}</span>
            </p>

            <div
              v-if="stage === 'downloadingClient' && clientProgressPercent !== null"
              class="mt-2.5 h-1.5 w-full max-w-md overflow-hidden rounded-full bg-border-default"
              role="progressbar"
              :aria-label="clientStatusText"
              :aria-valuenow="clientProgressPercent"
              aria-valuemin="0"
              aria-valuemax="100"
            >
              <div
                class="h-full rounded-full bg-accent transition-all duration-150"
                :style="{ width: `${clientProgressPercent}%` }"
              />
            </div>

            <p v-if="lastClientResult?.backupPath" class="mt-2 font-mono text-[11px] text-text-secondary break-all">
              {{ $t('settingsTab.updates.gameUpdater.client.backupLocation', { path: lastClientResult.backupPath }) }}
            </p>
          </div>

          <div class="flex shrink-0 items-center gap-2">
            <Button
              v-if="isClientBusy"
              variant="default"
              :icon="X"
              :disabled="stage === 'cancelling'"
              :label="$t('common.actions.cancel')"
              @click="cancelGameUpdate"
            />
            <template v-else>
              <Button
                v-if="clientInfo?.updateAvailable"
                variant="primary"
                :icon="Download"
                :disabled="isBusy || gameStore.isGameRunning"
                :label="$t('settingsTab.updates.gameUpdater.client.updateAction')"
                @click="onUpdateClient"
              />
              <Button
                variant="default"
                :icon="RefreshCw"
                :icon-class="{ 'animate-spin': stage === 'checking' }"
                :disabled="isBusy"
                :label="stage === 'checking' ? $t('settingsTab.updates.sections.updates.actions.checkingForUpdates') : $t('settingsTab.updates.sections.updates.actions.checkForUpdates')"
                @click="onCheck"
              />
            </template>
          </div>
        </div>
      </div>

      <!-- Resources preload card -->
      <div class="rounded-lg border border-border-subtle bg-surface-card p-4">
        <div class="flex flex-wrap items-center justify-between gap-4">
          <div class="min-w-0 flex-1">
            <div class="flex flex-wrap items-center gap-2">
              <span class="text-sm font-semibold text-text-primary">
                {{ $t('settingsTab.updates.gameUpdater.resources.title') }}
              </span>
              <span
                v-if="resourcesInfo?.catalogVersion"
                class="rounded border border-border-subtle bg-surface-panel px-2 py-0.5 font-mono text-xs text-text-secondary"
              >
                {{ resourcesInfo.catalogVersion }} · {{ formatVoiceBadge(resourcesInfo.voice) }}
              </span>
            </div>

            <p
              class="mt-1.5 flex items-center gap-1.5 text-xs wrap-break-word"
              :class="resourcesError ? 'text-error' : resourcesInfo?.needsGameRefresh ? 'text-warning' : resourcesInfo && resourcesInfo.missingBundles > 0 ? 'text-accent' : 'text-text-secondary'"
            >
              <AlertCircle v-if="resourcesError" class="h-3.5 w-3.5 shrink-0" />
              <AlertTriangle v-else-if="resourcesInfo?.needsGameRefresh" class="h-3.5 w-3.5 shrink-0" />
              <HardDriveDownload v-else-if="resourcesInfo && resourcesInfo.missingBundles > 0 && !isResourcesBusy" class="h-3.5 w-3.5 shrink-0" />
              <RefreshCw v-else-if="isResourcesBusy" class="h-3.5 w-3.5 shrink-0 animate-spin" />
              <CheckCircle2 v-else-if="resourcesInfo && !resourcesInfo.needsGameRefresh" class="h-3.5 w-3.5 shrink-0 text-success" />
              <span>{{ resourcesStatusText }}</span>
            </p>

            <div
              v-if="stage === 'downloadingResources' && resourcesProgressPercent !== null"
              class="mt-2.5 h-1.5 w-full max-w-md overflow-hidden rounded-full bg-border-default"
              role="progressbar"
              :aria-label="resourcesStatusText"
              :aria-valuenow="resourcesProgressPercent"
              aria-valuemin="0"
              aria-valuemax="100"
            >
              <div
                class="h-full rounded-full bg-accent transition-all duration-150"
                :style="{ width: `${resourcesProgressPercent}%` }"
              />
            </div>

          </div>

          <div class="flex shrink-0 items-center gap-2">
            <Button
              v-if="isResourcesBusy"
              variant="default"
              :icon="X"
              :disabled="stage === 'cancelling'"
              :label="$t('common.actions.cancel')"
              @click="cancelGameUpdate"
            />
            <Button
              v-else
              :variant="resourcesInfo && resourcesInfo.missingBundles > 0 ? 'primary' : 'default'"
              :icon="HardDriveDownload"
              :disabled="isBusy || gameStore.isGameRunning || !resourcesInfo || resourcesInfo.needsGameRefresh"
              :label="resourcesInfo && resourcesInfo.missingBundles > 0 ? $t('settingsTab.updates.gameUpdater.resources.downloadAction') : $t('settingsTab.updates.gameUpdater.resources.verifyAction')"
              @click="onDownloadResources"
            />
          </div>
        </div>
      </div>

      <CacheLocation
        :channel="channel"
        :disabled="updaterBusy || gameStore.isGameRunning"
        @busy="cacheBusy = $event"
        @changed="checkForGameUpdate(true)"
      />

      <!-- Options row -->
      <div class="grid grid-cols-1 gap-3 rounded-lg border border-border-subtle bg-surface-card p-4 sm:grid-cols-3">
        <div class="flex flex-col gap-1.5">
          <span class="text-xs font-medium text-text-secondary">
            {{ $t('settingsTab.updates.gameUpdater.options.channel') }}
          </span>
          <Select
            :model-value="channel"
            :options="channelOptions"
            :disabled="isBusy"
            size="sm"
            @update:model-value="onChannelChange"
          />
        </div>
        <div class="flex flex-col gap-1.5">
          <span class="text-xs font-medium text-text-secondary">
            {{ $t('settingsTab.updates.gameUpdater.options.voice') }}
          </span>
          <Select
            :model-value="voice"
            :options="voiceOptions"
            :disabled="isBusy"
            size="sm"
            @update:model-value="onVoiceChange"
          />
        </div>
        <div class="flex flex-col gap-1.5">
          <span class="text-xs font-medium text-text-secondary">
            {{ $t('settingsTab.updates.gameUpdater.options.jobs') }}
          </span>
          <Select
            :model-value="jobs"
            :options="jobsOptions"
            :disabled="isBusy"
            size="sm"
            @update:model-value="onJobsChange"
          />
        </div>
      </div>
    </div>
  </Section>
</template>
