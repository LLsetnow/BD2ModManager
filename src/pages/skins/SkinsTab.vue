<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useCharactersStore, type Character } from '../../stores/characters'
import { useGameStore } from '../../stores/game'
import { useModsStore, type BD2Mod } from '../../stores/mods'
import { useNotificationStore } from '../../stores/notification'
import { getErrorMessage } from '../../utils/errors'
import { getCharName, useLang } from '../../utils/formatCharName'
import { splitModToggleTargets } from '../../utils/modGrouping'
import { onBeforeRouteLeave, useRoute } from 'vue-router'
import { Shirt, RefreshCw, ArrowRight, SlidersHorizontal } from '@lucide/vue'
import { convertFileSrc, invoke } from '@tauri-apps/api/core'
import Image from '../../components/common/Image.vue'
import ToggleSwitch from '../../components/common/ToggleSwitch.vue'
import CharacterModal from '../characters/modals/CharacterModal.vue'

type Mapping = { sourceId: string; targetId: string; label: string; enabled: boolean }
type Settings = { schemaVersion: number; enabled: boolean; mappings: Mapping[]; selectedSkins: Record<string, string> }
type Change =
  | { type: 'setEnabled'; enabled: boolean }
  | { type: 'setAllMappings'; enabled: boolean }
  | { type: 'updateMapping'; sourceId: string; targetId: string; enabled: boolean }
  | { type: 'selectSkin'; sourceId: string; targetId: string }
type Costume = { id: string; characterId: number; name: string; costume: string; skinType: string }
type Status = { settings: Settings; costumes: Costume[]; installed: boolean; pluginCurrent: boolean; pluginVersion: string; settingsPath: string }
const { t } = useI18n()
const lang = useLang()
const charactersStore = useCharactersStore()
const modsStore = useModsStore()
const notificationStore = useNotificationStore()
const route = useRoute()
const status = ref<Status>()
const gameStore = useGameStore()
const selectedCostume = ref<Character | null>(null)
const showCostumeModal = ref(false)
const modsBusy = ref(false)
const modsError = ref('')
function targetMods(targetId: string) {
  const character = charactersStore.getCharacterById(targetId)
  if (!character) return []
  const ids = Array.isArray(character.id) ? [...character.id] : [character.id]
  return modsStore.extendedMods.filter(mod => {
    if (!mod.modType) return false
    const { type } = mod.modType
    if (type === 'Cutscene' || type === 'Standing') {
      return 'id' in mod.modType && ids.includes(mod.modType.id)
    }
    if (type === 'NPC') {
      if (!mod.character) return false
      const modCharIds = Array.isArray(mod.character.id) ? [...mod.character.id] : [mod.character.id]
      return modCharIds.some(id => ids.includes(id))
    }
    if (type === 'Dating') {
      return 'id' in mod.modType && mod.modType.id === character.dating_id
    }
    return false
  })
}
function enabledModsCount(targetId: string) {
  return targetMods(targetId).filter(mod => mod.enabled).length
}
function configureMods(targetId: string) {
  modsError.value = ''
  selectedCostume.value = charactersStore.getCharacterById(targetId)
  if (!selectedCostume.value) { modsError.value = t('interactionsTab.characterMissing'); return }
  showCostumeModal.value = true
}
async function runModAction(action: () => Promise<unknown>) {
  if (modsBusy.value || modsStore.isSyncing) return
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
watch(() => gameStore.bundledPluginUpdates, plugins => {
  if (plugins && status.value) Object.assign(status.value, plugins.skins)
})
const settings = ref<Settings>()
const highlightedSource = ref('')
const error = ref('')
const busy = ref(false)
let saveQueue: Promise<void> = Promise.resolve()
let saveRevision = 0
function costume(id: string) { return status.value?.costumes.find(c => c.id === id) }
function costumeNames(c: Costume) {
  const character = charactersStore.getCharacterById(c.id)
  return character ? getCharName(character, lang.value) : { character: c.name, costume: c.costume }
}
function title(id: string) { const c = costume(id); return c ? `${costumeNames(c).character} · ${costumeNames(c).costume}` : id }
function preview(id: string) { return convertFileSrc(`standing/${id}`, 'bd2assets') }
async function run(action: () => Promise<void>) {
  busy.value = true; error.value = ''
  try { await action() } catch (cause) { error.value = String(cause) } finally { busy.value = false }
}
async function load() {
  const result = await invoke<Status>('get_costume_skins')
  status.value = result; settings.value = structuredClone(result.settings)
}
async function refresh() { await saveQueue; await load() }
async function commit(change: Change) {
  const revision = ++saveRevision
  const payload = JSON.parse(JSON.stringify(change)) as Change
  error.value = ''
  const operation = saveQueue.then(() => invoke<Settings>('update_costume_skins', { change: payload }))
  saveQueue = operation.then(() => undefined, () => undefined)
  try {
    const next = await operation
    if (status.value) status.value.settings = structuredClone(next)
    if (revision === saveRevision) { settings.value = structuredClone(next) }
    return true
  } catch (cause) {
    error.value = t('skinsTab.autoSaveFailed', { reason: String(cause) })
    if (revision === saveRevision) {
      try { await load() } catch { if (status.value) settings.value = structuredClone(status.value.settings) }
    }
    return false
  }
}
const enabledCount = computed(() => settings.value?.mappings.filter(row => row.enabled).length ?? 0)
function enable(row: Mapping) {
  if (!settings.value) return
  if (!row.enabled && settings.value.selectedSkins[row.sourceId] === row.targetId) settings.value.selectedSkins[row.sourceId] = row.sourceId
  void commit({ type: 'updateMapping', sourceId: row.sourceId, targetId: row.targetId, enabled: row.enabled })
}
function setAllMappings(enabled: boolean) {
  if (!settings.value) return
  settings.value.mappings.forEach(row => {
    row.enabled = enabled
    if (!enabled && settings.value?.selectedSkins[row.sourceId] === row.targetId) {
      settings.value.selectedSkins[row.sourceId] = row.sourceId
    }
  })
  void commit({ type: 'setAllMappings', enabled })
}
function setEnabled(enabled: boolean) { void commit({ type: 'setEnabled', enabled }) }
onMounted(() => run(async () => {
  await load()
  const requested = route.query.source
  if (typeof requested === 'string' && settings.value?.mappings.some(m => m.sourceId === requested)) {
    highlightedSource.value = requested
    await nextTick()
    document.querySelector(`[data-skin-source="${requested}"]`)?.scrollIntoView({ behavior: 'smooth', block: 'center' })
  }
}))
onBeforeRouteLeave(async () => { await saveQueue })
</script>

<template>
  <div class="h-full overflow-y-auto p-6 space-y-5 text-text-primary">
    <div class="flex items-center justify-between gap-3">
      <div><h1 class="text-xl font-semibold flex items-center gap-2"><Shirt class="w-5 h-5" />{{ t('skinsTab.title') }}</h1>
        <p class="text-sm text-text-secondary mt-1">{{ t('skinsTab.description') }}</p></div>
      <button class="action" :disabled="busy" @click="run(refresh)"><RefreshCw class="w-4 h-4" />{{ t('common.actions.refresh') }}</button>
    </div>
    <p v-if="error" role="alert" class="rounded-lg border border-red-400/40 bg-red-500/10 p-3 text-sm text-red-400">{{ error }}</p>
    <p v-if="modsError" role="alert" class="rounded-lg border border-red-400/40 bg-red-500/10 p-3 text-sm text-red-400">{{ modsError }}</p>
    <template v-if="status && settings">
      <section class="panel flex items-center justify-between gap-4">
        <div><h2 class="font-semibold">{{ t('skinsTab.toggle') }}</h2>
          <p class="text-sm text-text-secondary mt-1">{{ t('skinsTab.toggleHelp') }}</p></div>
        <div class="flex items-center gap-3 shrink-0">
          <span class="text-sm text-text-secondary">{{ t(settings.enabled ? 'common.status.enabled' : 'common.status.disabled') }}</span>
          <ToggleSwitch v-model="settings.enabled" :label="t('skinsTab.toggle')" :disabled="busy" @update:model-value="setEnabled" />
        </div>
      </section>
      <section class="panel">
        <p class="font-medium">{{ t('skinsTab.plugin', { version: status.pluginVersion }) }}</p>
        <p class="text-sm text-text-secondary mt-1">{{ t(status.pluginCurrent ? 'common.plugin.current' : status.installed ? 'common.plugin.updateAvailable' : 'common.plugin.notInstalled') }}</p>
      </section>
      <section class="panel space-y-4">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div class="flex flex-wrap items-baseline gap-x-3 gap-y-1">
            <h2 class="font-semibold">{{ t('skinsTab.mappings', { count: settings.mappings.length }) }}</h2>
            <span class="text-xs text-text-secondary">{{ t('skinsTab.configured', { count: enabledCount, total: settings.mappings.length }) }}</span>
          </div>
          <div class="flex flex-wrap items-center gap-2">
            <button class="small-action" :disabled="busy" @click="setAllMappings(true)">{{ t('common.actions.enableAll') }}</button>
          </div>
        </div>
        <div class="mapping-grid">
          <article
            v-for="row in settings.mappings"
            :key="`${row.sourceId}-${row.targetId}`"
            :data-skin-source="row.sourceId"
            class="skin-card group"
            :class="[
              row.enabled ? 'skin-card-active' : 'skin-card-inactive',
              { 'ring-2 ring-accent border-accent/60': highlightedSource === row.sourceId }
            ]"
          >
            <div class="flex items-center gap-2 shrink-0">
              <div class="w-[4.75rem] h-[6.25rem] overflow-hidden rounded-lg border border-border-subtle bg-surface-panel shadow-xs">
                <Image :src="preview(row.sourceId)" :alt="title(row.sourceId)" class="w-full h-full object-cover object-top transition-transform duration-200 group-hover:scale-105" error-src="characters/standing/placeholder_character.png" />
              </div>
              <ArrowRight class="w-4 h-4 shrink-0 text-text-muted" />
              <div class="w-[4.75rem] h-[6.25rem] overflow-hidden rounded-lg border border-border-subtle bg-surface-panel shadow-xs">
                <Image :src="preview(row.targetId)" :alt="title(row.targetId)" class="w-full h-full object-cover object-top transition-transform duration-200 group-hover:scale-105" error-src="characters/standing/placeholder_character.png" />
              </div>
            </div>
            <div class="min-w-0 flex-1 flex flex-col justify-between gap-2.5">
              <div class="flex items-start justify-between gap-2.5">
                <div class="min-w-0 flex-1 space-y-0.5">
                  <p class="text-sm font-semibold text-text-primary leading-snug truncate" :title="row.label || title(row.targetId)">
                    {{ row.label || title(row.targetId) }}
                  </p>
                  <p class="text-xs text-text-secondary truncate" :title="title(row.targetId)">
                    {{ title(row.targetId) }}
                  </p>
                  <p class="text-[11px] font-mono text-text-muted pt-0.5">
                    {{ row.sourceId }} → {{ row.targetId }}
                  </p>
                </div>
                <ToggleSwitch
                  v-model="row.enabled"
                  :label="t('skinsTab.enable', { name: row.label || title(row.targetId) })"
                  :disabled="busy"
                  @update:model-value="enable(row)"
                />
              </div>
              <button
                class="mod-btn"
                :aria-label="t('interactionsTab.configureModsFor', { name: title(row.targetId) })"
                @click="configureMods(row.targetId)"
              >
                <span class="inline-flex items-center gap-1.5 min-w-0 truncate">
                  <SlidersHorizontal class="w-3.5 h-3.5 shrink-0 text-text-secondary" />
                  <span class="truncate">{{ t('interactionsTab.configureMods') }}</span>
                </span>
                <span
                  class="shrink-0 rounded-full px-2 py-0.5 text-[11px] font-medium"
                  :class="enabledModsCount(row.targetId) > 0 ? 'bg-accent-muted text-accent' : 'bg-surface-panel text-text-muted'"
                >
                  {{ t('interactionsTab.modsEnabled', { count: enabledModsCount(row.targetId), total: targetMods(row.targetId).length }) }}
                </span>
              </button>
            </div>
          </article>
        </div>
      </section>
    </template>
    <CharacterModal v-model:show="showCostumeModal" :selected-costume="selectedCostume" :toggle-mod="toggleMod" :busy="modsBusy" />
  </div>
</template>

<style scoped>
@reference '../../styles/main.css';
.panel { @apply rounded-xl border border-border-subtle bg-surface-panel p-4; }
.action { @apply inline-flex shrink-0 items-center justify-center gap-2 rounded-md border border-border-subtle px-3 py-2 text-sm cursor-pointer hover:bg-state-hover disabled:opacity-40 disabled:cursor-not-allowed; }
.small-action { @apply rounded-md border border-border-subtle bg-surface-card px-2.5 py-1.5 text-xs cursor-pointer transition-colors hover:bg-state-hover hover:border-border-default disabled:opacity-40; }
.mapping-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 24rem), 1fr));
  gap: 0.875rem;
}
.skin-card { @apply min-w-0 rounded-xl border bg-surface-card p-4 flex items-stretch gap-4 transition-all duration-150; }
.skin-card-active { @apply border-border-subtle hover:border-border-strong hover:shadow-sm; }
.skin-card-inactive { @apply border-border-subtle/70 opacity-65 hover:opacity-100 hover:border-border-default; }
.mod-btn { @apply w-full inline-flex items-center justify-between gap-2 rounded-lg border border-border-subtle bg-surface-panel/60 px-2.5 py-1.5 text-xs font-medium text-text-primary cursor-pointer transition-colors hover:bg-state-hover hover:border-border-default; }
</style>
