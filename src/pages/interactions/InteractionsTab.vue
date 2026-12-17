<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { Heart, RefreshCw, Search, SlidersHorizontal } from '@lucide/vue'
import { convertFileSrc } from '@tauri-apps/api/core'
import { storeToRefs } from 'pinia'
import { useI18n } from 'vue-i18n'
import { onBeforeRouteLeave } from 'vue-router'
import { useDatingInteractionsStore, type DatingScene } from '../../stores/datingInteractions'
import { useModsStore, type BD2Mod, type BD2ModExtended } from '../../stores/mods'
import { useCharactersStore, type Character } from '../../stores/characters'
import { useNotificationStore } from '../../stores/notification'
import { getErrorMessage } from '../../utils/errors'
import { formatCharName, getCharName, useLang } from '../../utils/formatCharName'
import { splitModToggleTargets } from '../../utils/modGrouping'
import Image from '../../components/common/Image.vue'
import ToggleSwitch from '../../components/common/ToggleSwitch.vue'
import CharacterModal from '../characters/modals/CharacterModal.vue'

const store = useDatingInteractionsStore()
const modsStore = useModsStore()
const charactersStore = useCharactersStore()
const notificationStore = useNotificationStore()
const { t, locale } = useI18n()
const lang = useLang()
const { status, settings, busy, message, error } = storeToRefs(store)
const { load, ensureLoaded, run, save, flushSaves } = store
const search = ref('')
const selectedCostume = ref<Character | null>(null)
const showCostumeModal = ref(false)
const modsBusy = ref(false)
const modsError = ref('')
const modControlsBusy = computed(() => modsBusy.value || modsStore.isSyncing)
const modsByScene = computed(() => {
  const grouped = new Map<string, BD2ModExtended[]>()
  for (const mod of modsStore.extendedMods) {
    if (mod.modType?.type !== 'Dating' || !/^\d+$/.test(mod.modType.id)) continue
    const sceneId = `illust_dating${Number(mod.modType.id)}`
    const entries = grouped.get(sceneId) ?? []
    entries.push(mod)
    grouped.set(sceneId, entries)
  }
  for (const entries of grouped.values()) {
    entries.sort((a, b) => (a.displayName || a.name).localeCompare(b.displayName || b.name, locale.value.replace(/_/g, '-')))
  }
  return grouped
})
function sceneMods(sceneId: string) { return modsByScene.value.get(sceneId) ?? [] }
function enabledModsCount(sceneId: string) { return sceneMods(sceneId).filter(mod => mod.enabled).length }
function configureMods(scene: DatingScene) {
  modsError.value = ''
  selectedCostume.value = charactersStore.getCharacterByDatingId(scene.sceneId.replace('illust_dating', ''))
  if (!selectedCostume.value) { modsError.value = t('interactionsTab.characterMissing'); return }
  showCostumeModal.value = true
}
async function runModAction(action: () => Promise<unknown>) {
  if (modControlsBusy.value) return
  modsBusy.value = true; modsError.value = ''
  try { await action() } catch (cause) {
    modsError.value = getErrorMessage(t, cause)
    notificationStore.add({ type: 'error', title: t('interactionsTab.modActionFailed'), message: modsError.value })
  } finally { modsBusy.value = false }
}
async function toggleMod(modOrMods: BD2Mod | BD2Mod[]) {
  const { toEnable, toDisable } = splitModToggleTargets(modOrMods)
  if (!toEnable.length && !toDisable.length) return
  await runModAction(async () => {
    if (toEnable.length) await modsStore.enableMods(toEnable.map(mod => mod.name))
    if (toDisable.length) await modsStore.disableMods(toDisable.map(mod => mod.name))
  })
}
const visibleScenes = computed(() => settings.value?.scenes.filter(s => `${sceneTitle(s)} ${s.title} ${s.sceneId}`.toLowerCase().includes(search.value.trim().toLowerCase())) ?? [])
const nativeCount = computed(() => settings.value?.scenes.filter(s => s.nativeEnabled).length ?? 0)
function sceneTitle(scene: DatingScene) {
  const character = charactersStore.getCharacterByDatingId(scene.sceneId.replace('illust_dating', ''))
  return character ? formatCharName(character, lang.value) : scene.title
}
function sceneParts(scene: DatingScene) {
  const character = charactersStore.getCharacterByDatingId(scene.sceneId.replace('illust_dating', ''))
  if (character) return getCharName(character, lang.value)
  const [name, ...rest] = scene.title.split(' · ')
  return { character: name || scene.title, costume: rest.join(' · ') }
}
function portrait(scene: DatingScene) { return convertFileSrc(`standing/${String(scene.costumeId).padStart(6, '0')}`, 'bd2assets') }
function setAllNativeEntries(enabled: boolean) {
  settings.value?.scenes.forEach(scene => { scene.nativeEnabled = enabled })
  void save()
}
onMounted(() => run(ensureLoaded))
onBeforeRouteLeave(async () => { await flushSaves() })
</script>

<template>
  <div class="h-full overflow-y-auto text-text-primary p-6 space-y-5">
    <div class="flex items-center justify-between gap-4">
      <div><h1 class="text-xl font-semibold flex items-center gap-2"><Heart class="w-5 h-5" />{{ t('interactionsTab.title') }}</h1><p class="text-sm text-text-secondary mt-1">{{ t('interactionsTab.description') }}</p></div>
      <button class="action" :disabled="busy" @click="run(load)"><RefreshCw class="w-4 h-4" />{{ t('common.actions.refresh') }}</button>
    </div>
    <p v-if="error" role="alert" class="rounded-lg border border-red-400/40 bg-red-500/10 text-red-400 p-3 text-sm">{{ error }}</p>
    <p v-if="modsError" role="alert" class="rounded-lg border border-red-400/40 bg-red-500/10 text-red-400 p-3 text-sm">{{ modsError }}</p>
    <p v-if="message" role="status" class="rounded-lg border border-border-subtle bg-accent-muted p-3 text-sm">{{ t(message) }}</p>
    <template v-if="settings && status">
      <section class="panel flex items-center justify-between gap-4">
        <div><h2 class="font-semibold">{{ t('interactionsTab.management') }}</h2><p class="text-sm text-text-secondary mt-1">{{ t('interactionsTab.managementHelp') }}</p></div>
        <div class="flex items-center gap-3 shrink-0">
          <span class="text-sm text-text-secondary">{{ t(settings.enabled ? 'common.status.enabled' : 'common.status.disabled') }}</span>
          <ToggleSwitch v-model="settings.enabled" :label="t('interactionsTab.managementToggle')" :disabled="busy" @update:model-value="void save()" />
        </div>
      </section>
      <section class="panel">
        <p class="font-medium">{{ t('interactionsTab.plugin', { version: status.pluginVersion }) }}</p>
        <p class="text-sm text-text-secondary mt-1">{{ t(status.pluginCurrent ? 'common.plugin.current' : status.installed ? 'common.plugin.updateAvailable' : 'common.plugin.notInstalled') }}</p>
      </section>
      <section class="panel space-y-4">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div class="flex flex-wrap items-baseline gap-x-3 gap-y-1">
            <h2 class="font-semibold">{{ t('interactionsTab.characters', { count: settings.scenes.length }) }}</h2>
            <span class="text-xs text-text-secondary">{{ t('interactionsTab.configured', { count: nativeCount, total: settings.scenes.length }) }}</span>
          </div>
          <div class="flex flex-wrap items-center gap-2">
            <button class="small-action" :disabled="busy" @click="setAllNativeEntries(true)">{{ t('common.actions.enableAll') }}</button>
            <button class="small-action" :disabled="busy" @click="setAllNativeEntries(false)">{{ t('common.actions.disableAll') }}</button>
            <label class="search-field">
              <Search class="w-4 h-4 text-text-secondary shrink-0" />
              <input v-model="search" class="w-48 max-w-full bg-transparent text-sm text-text-primary placeholder:text-text-secondary focus:outline-none" :placeholder="t('interactionsTab.search')" :aria-label="t('interactionsTab.searchLabel')" />
            </label>
          </div>
        </div>
        <p v-if="!settings.enabled" class="text-sm text-text-secondary">{{ t('interactionsTab.disabledHelp') }}</p>
        <div class="interaction-grid">
          <article
            v-for="scene in visibleScenes"
            :key="scene.sceneId"
            class="scene-card group"
            :class="scene.nativeEnabled ? 'scene-card-active' : 'scene-card-inactive'"
          >
            <div class="relative w-[4.5rem] h-[5.75rem] shrink-0 overflow-hidden rounded-lg border border-border-subtle bg-surface-panel shadow-xs">
              <Image
                :src="portrait(scene)"
                :alt="sceneTitle(scene)"
                class="w-full h-full object-cover object-top transition-transform duration-200 group-hover:scale-105"
                error-src="characters/standing/placeholder_character.png"
              />
            </div>
            <div class="min-w-0 flex-1 flex flex-col justify-between gap-2.5">
              <div class="flex items-start justify-between gap-2.5">
                <div class="min-w-0 flex-1">
                  <h3 class="text-sm font-semibold text-text-primary leading-snug truncate" :title="sceneParts(scene).character">{{ sceneParts(scene).character }}</h3>
                  <p v-if="sceneParts(scene).costume" class="text-xs text-text-secondary truncate mt-0.5" :title="sceneParts(scene).costume">{{ sceneParts(scene).costume }}</p>
                </div>
                <ToggleSwitch v-model="scene.nativeEnabled" :label="t('interactionsTab.nativeFor', { name: sceneTitle(scene) })" :disabled="busy" @update:model-value="void save()" />
              </div>
              <button
                class="mod-btn"
                :aria-label="t('interactionsTab.configureModsFor', { name: sceneTitle(scene) })"
                @click="configureMods(scene)"
              >
                <span class="inline-flex items-center gap-1.5 min-w-0 truncate">
                  <SlidersHorizontal class="w-3.5 h-3.5 shrink-0 text-text-secondary" />
                  <span class="truncate">{{ t('interactionsTab.configureMods') }}</span>
                </span>
                <span
                  class="shrink-0 rounded-full px-2 py-0.5 text-[11px] font-medium"
                  :class="enabledModsCount(scene.sceneId) > 0 ? 'bg-accent-muted text-accent' : 'bg-surface-panel text-text-muted'"
                >
                  {{ t('interactionsTab.modsEnabled', { count: enabledModsCount(scene.sceneId), total: sceneMods(scene.sceneId).length }) }}
                </span>
              </button>
            </div>
          </article>
        </div>
        <p v-if="!visibleScenes.length" class="py-5 text-center text-sm text-text-secondary">{{ t('interactionsTab.empty') }}</p>
      </section>
    </template>
    <CharacterModal v-model:show="showCostumeModal" :selected-costume="selectedCostume" :toggle-mod="toggleMod" initial-tab="Dating" :busy="modsBusy" />
  </div>
</template>

<style scoped>
@reference '../../styles/main.css';
.panel { @apply rounded-xl border border-border-subtle bg-surface-panel p-4; }
.action { @apply inline-flex shrink-0 items-center justify-center gap-2 rounded-md border border-border-subtle px-3 py-2 text-sm cursor-pointer hover:bg-state-hover disabled:opacity-40 disabled:cursor-default; }
.small-action { @apply rounded-md border border-border-subtle bg-surface-card px-2.5 py-1.5 text-xs cursor-pointer transition-colors hover:bg-state-hover hover:border-border-default disabled:opacity-40; }
.search-field { @apply inline-flex items-center gap-2 rounded-md border border-border-subtle bg-surface-input px-2.5 py-1.5 transition-colors focus-within:border-border-focus; }
.interaction-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 20.5rem), 1fr)); gap: 0.75rem; }
.scene-card { @apply min-w-0 rounded-xl border bg-surface-card p-3 flex items-stretch gap-3.5 transition-all duration-150; }
.scene-card-active { @apply border-border-subtle hover:border-border-strong hover:shadow-sm; }
.scene-card-inactive { @apply border-border-subtle/70 opacity-70 hover:opacity-100 hover:border-border-default; }
.mod-btn { @apply w-full inline-flex items-center justify-between gap-2 rounded-lg border border-border-subtle bg-surface-panel/60 px-2.5 py-1.5 text-xs font-medium text-text-primary cursor-pointer transition-colors hover:bg-state-hover hover:border-border-default; }
</style>
