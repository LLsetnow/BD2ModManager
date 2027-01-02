<script setup lang="ts">
import { Bell, Bolt, ChevronRight, Component, FolderMinus, FolderSync, GalleryHorizontalEnd, Heart, Play, Puzzle, Settings, Users, Shirt, Pencil } from '@lucide/vue';

import { plugins } from '../../pages/generated-plugins'
const pluginIcons: Record<string, typeof Heart> = { Heart, Shirt }
import { computed, onMounted, ref } from 'vue';
import { useRouter } from 'vue-router';
import { useI18n } from 'vue-i18n';

import { invoke } from '@tauri-apps/api/core';

import { useModsStore } from '../../stores/mods';
import { useLoggingStore } from '../../stores/logging';
import { useProfilesStore } from '../../stores/profiles.ts';
import { useNotificationStore } from '../../stores/notification.ts';
import { useGameStore } from '../../stores/game.ts';
import { useConfirm } from '../../plugins/ConfirmService';
import { getErrorMessage } from '../../utils/errors';

import NavigationSection from './NavigationSection.vue'
import NavigationButton from './NavigationButton.vue';
import Button from '../common/Button.vue';
import MultiButton from '../common/MultiButton.vue';
import Select from '../common/Select.vue';
import { globalModals } from '../../composables/useGlobalModals.ts';
import { useModder } from '../../composables/useModder';
import { useGluRing } from '../../composables/useGluRing';
import { useModSync } from '../../composables/useModSync';
import { useGameUpdater } from '../../composables/useGameUpdater';

const { t } = useI18n()
const notificationStore = useNotificationStore()
const confirm = useConfirm()
const loggingStore = useLoggingStore()
const modsStore = useModsStore()
const gameStore = useGameStore()
const { syncMods, unsyncMods } = useModSync()
const isOpeningResources = ref(false)
const router = useRouter()
const modder = useModder()
const gluring = useGluRing()
const { hasPendingGameUpdate } = useGameUpdater()

function openGameUpdates() {
    void router.push({ name: 'settings', query: { tab: 'updates' } })
}

onMounted(() => {
    modder.refreshModder().catch(error => loggingStore.logError('Could not check BD Modder:', error))
    gluring.refreshGluRing().catch(error => loggingStore.logError('Could not check BD2GluRing:', error))
})

async function openModder() {
    try {
        await modder.refreshModder()
        if (modder.installed.value) await invoke('launch_modder')
        else await router.push({ name: 'mod-loader', hash: '#bd-modder' })
    } catch (error) {
        notificationStore.add({ type: 'error', title: 'BD Modder', message: getErrorMessage(t, error) })
    }
}

async function openGluRing() {
    try {
        await gluring.refreshGluRing()
        if (gluring.installed.value) await gluring.launchGluRing()
        else await router.push({ name: 'settings', query: { tab: 'updates' }, hash: '#bd2-gluring' })
    } catch (error) {
        notificationStore.add({ type: 'error', title: t('sidebar.tabs.gluring'), message: getErrorMessage(t, error) })
    }
}

async function openOfficialResources() {
    if (isOpeningResources.value) return
    isOpeningResources.value = true
    try {
        await invoke('open_official_resources')
    } catch (error) {
        loggingStore.logError('Failed to open ModPreview for official resources:', error)
        notificationStore.add({
            type: 'error',
            title: t('sidebar.tabs.officialResources'),
            message: getErrorMessage(t, error),
        })
    } finally {
        isOpeningResources.value = false
    }
}

async function launchGame(vanilla: boolean = false) {
    if (modsStore.isSyncNeeded && !vanilla) {
        const result = await confirm.confirm({
            title: t('sidebar.confirmations.unsyncedMods.title'),
            message: t('sidebar.confirmations.unsyncedMods.message'),
            acceptButton: { label: t('sidebar.confirmations.unsyncedMods.actions.launchAnyway') },
            rejectButton: { label: t('common.actions.cancel') }
        })
        if (!result.confirmed) return
    }

    await invoke("launch_game", {
            vanilla
        }).then(() => {
            notificationStore.add({ type: 'success', title: t('sidebar.notifications.launchGame.success.title'), duration: 3000 })
        }).catch((error) => {
            loggingStore.logError('Failed to launch game', error)
            notificationStore.add({ type: 'error', title: t('sidebar.notifications.launchGame.error.title'), message: t('sidebar.notifications.launchGame.error.message'), duration: 5000 })
        })
}

const headerImage = computed(() => {
    if (import.meta.env.DEV) return `headers/header7.webp`
    return `headers/header${Math.floor(Math.random() * 13) + 1}.webp`
})

const profilesStore = useProfilesStore()
function onProfileSelected(profile_id: string) {
    profilesStore.switchProfile(profile_id)
}
</script>

<template>
    <div
        class="flex flex-col min-h-0 h-full gap-0 overflow-hidden w-60 min-[1152px]:w-70 shrink-0 border-r border-border-subtle bg-surface-panel">

        <div class="flex-1 min-h-0 overflow-y-auto">
        <!-- header -->
        <div class="h-32 [@media(max-height:820px)]:h-16 [@media(max-height:630px)]:h-12 flex items-center flex-col justify-center gap-1 relative shrink-0 group-hover">
            <span class="font-cinzel font-bold text-xl z-2">BROWNDUST II</span>
            <span v-if="gameStore.gameVersion" class="text-xs font-semibold flex gap-2 items-center justify-center z-2">
                {{ $t('sidebar.gameVersion', { version: gameStore.gameVersion }) }}
                <button
                    v-if="hasPendingGameUpdate"
                    type="button"
                    class="rounded-full bg-accent/20 px-1.5 py-0.5 text-[10px] font-medium text-accent hover:bg-accent/30 transition-colors cursor-pointer"
                    @click="openGameUpdates"
                >
                    {{ $t('settingsTab.updates.gameUpdater.updateBadge') }}
                </button>
            </span>
            <img :src="headerImage"
                class="absolute top-0 inset-x-0 w-full h-full object-cover opacity-60 group-hover:opacity-100 mask-[linear-gradient(to_bottom,black_0%,rgba(0,0,0,.6)_45%,rgba(0,0,0,.2)_75%,transparent_100%)] pointer-events-none select-none" />
        </div>

        <!-- navigation -->
        <div class="relative">
            <NavigationSection :title="$t('sidebar.sections.navigation')">
                <NavigationButton :icon="Component" :label="$t('sidebar.tabs.mods')" value="mods" />
                <NavigationButton :icon="Users" :label="$t('sidebar.tabs.characters')" value="characters" />
                <template v-for="entry in plugins" :key="entry.id">
                    <NavigationButton v-if="entry.sidebar && gameStore.bundledPluginUpdates?.[entry.id]?.installed"
                        :icon="pluginIcons[entry.icon] ?? Puzzle" :label="$t(entry.label)" :value="entry.route" />
                </template>
                <NavigationButton v-if="gameStore.modPreviewVersion" :icon="GalleryHorizontalEnd" :label="$t('sidebar.tabs.officialResources')"
                    :disabled="isOpeningResources" @click="openOfficialResources" />
                <NavigationButton v-if="gluring.installed.value" :icon="Bell" :label="$t('sidebar.tabs.gluring')" @click="openGluRing" />
                <NavigationButton :icon="Pencil" label="BD Modder" @click="openModder" />
            </NavigationSection>
            <NavigationSection :title="$t('sidebar.sections.settings')">
                <NavigationButton :icon="Bolt" :label="$t('sidebar.tabs.profiles')" value="profiles" />
                <NavigationButton :icon="Puzzle" :label="$t('sidebar.tabs.modLoader')" value="mod-loader" />
                <NavigationButton :icon="Settings" :label="$t('sidebar.tabs.settings')" value="settings" />
            </NavigationSection>
        </div>

        <!-- profile section -->
        <div class="relative">
            <NavigationSection :title="$t('sidebar.sections.currentProfile')">
                <Select :model-value="profilesStore.activeProfileId"
                    :options="profilesStore.sortedProfiles.map(p => ({ label: p.name, value: p.id }))"
                    :placeholder="$t('sidebar.sections.currentProfilePlaceholder')"
                    @update:model-value="onProfileSelected" />
            </NavigationSection>
        </div>

        </div>

        <div class="mx-2 flex shrink-0 border-t border-border-default">
            <button class="bg-transparent text-sm text-text-secondary cursor-pointer flex w-full items-center justify-between gap-1 px-2 py-2 rounded-md hover:bg-state-hover transition-all duration-150 ease-in-out"
            @click="globalModals.whatsNew.showModal()">
                {{ $t("whatsNew.title") }}
                <ChevronRight class="w-4 h-4 text-text-secondary inline-block" />
            </button>
        </div>
         
        <div class="mx-2 mb-2 flex shrink-0 flex-col gap-1.5">
            <div class="grid grid-cols-2 gap-1.5">
                <Button :variant="modsStore.isSyncNeeded ? 'primary' : 'default'" :disabled="modsStore.isSyncing"
                    :icon="FolderSync" :label="$t('modsTab.actions.syncMods')"
                    class="w-full min-w-0 justify-center px-1!" label-class="whitespace-normal! leading-[15px] text-[13px]"
                    :class="{ 'animate-pulse-2 hover:animate-none transition-colors': modsStore.isSyncNeeded }"
                    @click="syncMods()" />
                <Button variant="default" :disabled="modsStore.isSyncing"
                    :icon="FolderMinus" :label="$t('modsTab.actions.unsyncMods')"
                    class="w-full min-w-0 justify-center px-1!" label-class="whitespace-normal! leading-[15px] text-[13px]"
                    @click="unsyncMods()" />
            </div>
            <MultiButton :label="$t('sidebar.actions.launchGame')" :icon="Play" variant="primary" size="lg"
                class="w-full [&>button:first-child]:flex-1" @click="launchGame()"
                :actions="[
                    {
                        label: $t('sidebar.actions.launchGameWithoutMods'),
                        icon: Play,
                        clicked: () => launchGame(true)
                    },
                ]" />
        </div>
    </div>
</template>

<style scoped></style>
