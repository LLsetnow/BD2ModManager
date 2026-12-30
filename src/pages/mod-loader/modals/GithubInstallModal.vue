<script setup lang="ts">
import { computed, ref, watch, onBeforeUnmount } from 'vue';
import { DownloadIcon, SquareArrowOutUpRight, TriangleAlert, Upload } from '@lucide/vue';
import { useI18n } from 'vue-i18n'
import { openUrl } from '@tauri-apps/plugin-opener';
import Modal from '../../../components/common/Modal.vue';
import Button from '../../../components/common/Button.vue';
import Checkbox from '../../../components/common/Checkbox.vue';
import { useLoggingStore } from '../../../stores/logging';
import { brownDustXReleases, type GithubRelease as Release, type ReleaseAsset } from '../../../utils/brownDustX'

const loggingStore = useLoggingStore()
const { t } = useI18n()

const showModal = defineModel('show', {
    type: Boolean,
    required: true
});

const emit = defineEmits<{
    close: []
    onVersionSelect: [downloadUrl: string, tag: string]
    installFromFile: []
}>()

const props = defineProps({
    title: {
        type: String,
        required: false
    },
    componentName: {
        type: String,
        required: false
    },
    releasesUrl: {
        type: String,
        required: false
    },
    recommendedVersion: {
        type: String,
        required: false,
        default: 'latest'
    },
    assetsFilterRegex: {
        type: RegExp,
        required: false
    },
    installRecommendedOnly: {
        type: Boolean,
        default: false
    },
    loadRecommended: {
        type: Function as import('vue').PropType<() => Promise<string | null>>,
        required: false
    },
    errorMessage: {
        type: String as import('vue').PropType<string | null>,
        required: false,
        default: null
    },
    releasesPageUrl: {
        type: String,
        required: false
    },
    allowLocalInstall: {
        type: Boolean,
        default: false
    }
})

interface GithubRelease {
    version: string;
    published_at?: string;
    downloadUrl: string;
}

const isLoading = ref(false)
const releases = ref([] as GithubRelease[])
const enableOtherVersions = ref(false)
const loadError = ref<string | null>(null)
const displayedError = computed(() => props.errorMessage || loadError.value)
const resolvedRecommendedVersion = computed(() =>
    props.recommendedVersion === 'latest'
        ? releases.value[0]?.version ?? ''
        : props.recommendedVersion
)

function filterAssets(assets: ReleaseAsset[]) {
    if (!props.assetsFilterRegex) return assets

    return assets.filter(asset => props.assetsFilterRegex?.test(asset.name) && asset.name.endsWith('.zip'))
}

let request: AbortController | undefined
onBeforeUnmount(() => request?.abort())

async function getReleases() {
    request?.abort()
    request = new AbortController()
    const { signal } = request
    releases.value = []
    isLoading.value = true
    loadError.value = null

    try {
        if (props.loadRecommended) {
            const version = await props.loadRecommended()
            if (signal.aborted) return
            releases.value = version ? [{ version, downloadUrl: '' }] : []
            return
        }
        if (!props.releasesUrl) return
        const response = await fetch(props.releasesUrl, { signal })
        if (!response.ok) throw new Error(`GitHub returned ${response.status}`)

        const data: Release[] = await response.json()
        if (signal.aborted) return
        if (props.componentName === 'BrownDustX') {
            releases.value = brownDustXReleases(data).slice(0, 10)
            return
        }

        // filter out pre-releases and limit to 10, then map to our GithubRelease type, filtering the assets
        releases.value = data.filter(release => !release.prerelease && !release.draft).map(release => ({
            version: release.tag_name,
            published_at: release.published_at,
            downloadUrl: filterAssets(release.assets)
                .find(asset => !props.installRecommendedOnly || release.assets.some((signature: { name: string }) => signature.name === `${asset.name}.sig`))
                ?.browser_download_url,
        })).filter((release): release is typeof release & { downloadUrl: string } => !!release.downloadUrl)

        if (props.installRecommendedOnly) {
            const components = (tag: string) => tag.match(/-v(\d+)\.(\d+)\.(\d+)$/)?.slice(1).map(Number)
            releases.value = releases.value.filter(release => components(release.version))
            releases.value.sort((left, right) => {
                const a = components(left.version)!
                const b = components(right.version)!
                return b[0] - a[0] || b[1] - a[1] || b[2] - a[2]
            })
        }

        // put the recommended version on top
        if (props.recommendedVersion !== 'latest') {
            releases.value.sort((a, b) => {
                if (a.version === props.recommendedVersion) return -1
                if (b.version === props.recommendedVersion) return 1
                return 0;
            });
        }
        releases.value = releases.value.slice(0, 10)
    } catch (error) {
        if (signal.aborted) return
        releases.value = []
        loadError.value = t('modLoaderTab.pageUpdate.network')
        loggingStore.logError(`Error getting github releases from ${props.releasesUrl}:`, error)
    } finally {
        if (!signal.aborted) isLoading.value = false
    }
}

watch(() => showModal.value,
    async (newVal) => {
        enableOtherVersions.value = false
        if (!newVal) {
            request?.abort()
            isLoading.value = false
        } else {
            await getReleases();
        }
    }
);

function formatDate(dateString: string) {
    return new Date(dateString).toLocaleDateString()
}

function handleVersionSelected(downloadUrl: string, tag: string) {
    showModal.value = false
    emit('onVersionSelect', downloadUrl, tag)
}

function handleInstallFromFile() {
    showModal.value = false
    emit('installFromFile')
}
</script>

<template>
    <Modal v-model:show="showModal" @close="showModal = false" size="lg"
        :title="props.title || $t('modLoaderTab.modals.installFromGithub.title')">
        <template #footer>
            <div class="flex justify-between items-center gap-2 p-2">
                <div class="flex flex-wrap items-center gap-2">
                    <Button v-if="props.allowLocalInstall && releases.length > 0" variant="text" :icon="Upload"
                        :label="$t('modLoaderTab.actions.selectFile')" @click="handleInstallFromFile" />
                    <Button v-if="props.releasesPageUrl && releases.length > 0" variant="text" :icon="SquareArrowOutUpRight"
                        :label="$t('modLoaderTab.modals.installFromGithub.actions.openReleasesPage')"
                        @click="openUrl(props.releasesPageUrl)" />
                </div>
                <Button :label="$t('common.actions.cancel')" @click="$emit('close')" />
            </div>
        </template>

        <div class="p-4">
            <div v-if="isLoading" role="status" class="empty-state">
                {{ $t('modLoaderTab.modals.installFromGithub.loading') }}
            </div>

            <div v-else-if="releases.length > 0" class="space-y-4">
                <div v-if="enableOtherVersions && !props.installRecommendedOnly">
                    <p class="text-sm text-warning flex gap-2">
                        <TriangleAlert class="w-4 h-4 shrink-0 text-warning" />
                        {{ $t('modLoaderTab.modals.installFromGithub.enableOtherVersionsWarning') }}
                    </p>
                </div>
                <div class="space-y-2 overflow-y-auto max-h-96">
                    <div v-for="release in releases" :key="release.version">
                        <div
                            class="w-full flex items-center gap-3 p-3 border border-border-default rounded-lg bg-surface-panel transition-opacity"
                            :class="[
                                release.version === resolvedRecommendedVersion || enableOtherVersions
                                    ? ''
                                    : 'opacity-40 cursor-not-allowed select-none'
                            ]"
                        >
                            <div class="flex flex-col min-w-0 flex-1 items-start justify-center">
                                <div class="flex items-center gap-2">
                                    <span class="text-text-primary wrap-anywhere font-semibold">{{ props.componentName ? `${props.componentName} ${release.version}` : release.version }}</span>
                                    <span
                                        v-if="release.version === resolvedRecommendedVersion"
                                        class="text-xs px-2.5 py-1 rounded-full bg-success-bg font-bold text-success "
                                    >
                                        {{ $t('modLoaderTab.modals.installFromGithub.badges.recommended') }}
                                    </span>
                                </div>
                                <span v-if="release.published_at" class="text-sm font-mono text-text-secondary">
                                    {{ formatDate(release.published_at) }}
                                </span>
                            </div>
                            <Button
                                variant="default"
                                :icon="DownloadIcon"
                                :label="$t('modLoaderTab.modals.installFromGithub.actions.install')"
                                :disabled="release.version !== resolvedRecommendedVersion && (props.installRecommendedOnly || !enableOtherVersions)"
                                @click="handleVersionSelected(release.downloadUrl, release.version)"
                            />
                        </div>
                    </div>
                </div>

                <div v-if="!props.installRecommendedOnly" class="border-border-default space-y-2">
                    <Checkbox
                        v-model="enableOtherVersions"
                        :label="$t('modLoaderTab.modals.installFromGithub.options.enableOtherVersions')"
                    />
                </div>
            </div>

            <div v-else class="text-center py-8 space-y-4">
                <div class="space-y-2">
                    <p class="text-text-secondary">{{ $t('modLoaderTab.modals.installFromGithub.failedToLoadVersions') }}</p>
                    <p v-if="displayedError"
                        role="alert" class="feedback-error max-w-md mx-auto">
                        {{ displayedError }}
                    </p>
                </div>
                <div class="flex flex-wrap items-center justify-center gap-2">
                    <Button variant="primary" :label="$t('modLoaderTab.modals.installFromGithub.actions.retry')" @click="getReleases" />
                    <Button v-if="props.allowLocalInstall" variant="default" :icon="Upload"
                        :label="$t('modLoaderTab.actions.selectFile')" @click="handleInstallFromFile" />
                    <Button v-if="props.releasesPageUrl" variant="text" :icon="SquareArrowOutUpRight"
                        :label="$t('modLoaderTab.modals.installFromGithub.actions.openReleasesPage')"
                        @click="openUrl(props.releasesPageUrl)" />
                </div>
            </div>
        </div>
    </Modal>
</template>
