<script setup lang="ts">
import { X, Calendar, Eye, Tag, Columns3, Trash2, Shirt, ChevronDown, ChevronRight } from '@lucide/vue';
import { useRouter } from 'vue-router';

import { computed, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { Tab, TabGroup, TabList, TabPanels, TabPanel } from '@headlessui/vue';

import { convertFileSrc } from '@tauri-apps/api/core';

import { Character } from '../../../stores/characters';
import { BD2Mod, useModsStore } from '../../../stores/mods';
import { useNotificationStore } from '../../../stores/notification.ts';
import { useLoggingStore } from '../../../stores/logging';

import { getErrorMessage } from '../../../utils/errors';
import { getCharName, useLang } from '../../../utils/formatCharName.ts';
import { groupModsForDisplay, isModEnableable, type ModDisplayItem } from '../../../utils/modGrouping';
import { useModDelete } from '../../../composables/useModDelete.ts';

import Modal from '../../../components/common/Modal.vue';
import Image from '../../../components/common/Image.vue';
import Button from '../../../components/common/Button.vue';
import Checkbox from '../../../components/common/Checkbox.vue';

const loggingStore = useLoggingStore();
const notificationStore = useNotificationStore();
const { t } = useI18n();

const show = defineModel('show', {
    type: Boolean,
    required: true,
});

const props = defineProps<{
    selectedCostume: Character | null;
    toggleMod: (mod: BD2Mod | BD2Mod[]) => void;
    initialTab?: 'Standing' | 'Cutscene' | 'Dating';
    busy?: boolean;
}>();

const modsStore = useModsStore();
const { deleteMods } = useModDelete();
const isOpeningPreview = ref(false);
const expandedGroups = ref<Record<string, boolean>>({});
watch(() => props.selectedCostume?.id, () => {
    expandedGroups.value = {};
});
const router = useRouter();
function manageSkins() {
    const source = props.selectedCostume?.costume_id;
    show.value = false;
    router.push({ name: 'skins', query: source ? { source } : {} });
}

const costumeIds = computed((): string[] => {
    const id = props.selectedCostume?.id;
    return Array.isArray(id) ? [...id] : id ? [id as string] : [];
});

const installedMods = computed(() => {
    if (!props.selectedCostume) return [];
    return modsStore.extendedMods.filter(mod => {
        if (!mod.modType) return false;
        const { type } = mod.modType;
        if (['Cutscene', 'Standing'].includes(type)) {
            return 'id' in mod.modType && costumeIds.value.includes(mod.modType.id);
        }
        if (type === 'NPC') {
            if (!mod.character) return false;
            const modCharIds = Array.isArray(mod.character.id) ? [...mod.character.id] : [mod.character.id];
            return modCharIds.some(id => costumeIds.value.includes(id));
        }
        if (type === 'Dating') {
            return 'id' in mod.modType && mod.modType.id === props.selectedCostume?.dating_id;
        }
        return false;
    });
});

const modsByType = computed(() => {
    const grouped = {
        Standing: [] as BD2Mod[],
        Cutscene: [] as BD2Mod[],
        Dating: [] as BD2Mod[]
    };
    installedMods.value.forEach(mod => {
        const type = mod.modType?.type === 'NPC' ? 'Standing' : mod.modType?.type;
        if (type && type in grouped) {
            grouped[type as keyof typeof grouped].push(mod);
        }
    });
    return grouped;
});

const groupedDisplayByType = computed(() => ({
    Standing: groupModsForDisplay(modsByType.value.Standing),
    Cutscene: groupModsForDisplay(modsByType.value.Cutscene),
    Dating: groupModsForDisplay(modsByType.value.Dating),
}));

function toggleGroup(entry: Extract<ModDisplayItem<BD2Mod>, { kind: 'group' }>) {
    if (entry.allEnabled) {
        const toDisable = entry.mods.filter(m => m.enabled);
        if (toDisable.length) props.toggleMod(toDisable);
    } else {
        const toEnable = entry.enableableMods.filter(m => !m.enabled);
        if (toEnable.length) props.toggleMod(toEnable);
    }
}

function toggleGroupExpanded(groupId: string) {
    expandedGroups.value[groupId] = !expandedGroups.value[groupId];
}

const enabledModsCount = computed(() =>
    installedMods.value.filter(mod => mod.enabled).length
);

async function openPreviewMod(mod: BD2Mod | BD2Mod[]) {
    if (isOpeningPreview.value) return;
    isOpeningPreview.value = true;
    modsStore.previewMods(Array.isArray(mod) ? mod.map(entry => entry.name) : [mod.name]).then(() => {
        loggingStore.logDebug("Mod preview opened successfully");
    }).catch((error) => {
        let errorMsg = getErrorMessage(t, error);
        notificationStore.add({
            type: "error",
            closable: true,
            title: t("modsTab.notifications.previewMod.error.title"),
            message: errorMsg,
            duration: 5000
        });
        loggingStore.logError("Error previewing mod:", error);
    }).finally(() => {
        isOpeningPreview.value = false;
    });
}

const imageUrl = computed(() => {
    if (!props.selectedCostume) return "#"
    const ids = Array.isArray(props.selectedCostume.id)
        ? props.selectedCostume.id.join(',')
        : props.selectedCostume.id
    return convertFileSrc(`standing/${ids}`, "bd2assets")
})

const lang = useLang()

const charName = computed(() => {   
    if (!props.selectedCostume) return
    return getCharName(props.selectedCostume, lang.value)
})
</script>

<template>
    <Modal v-model:show="show" size="lg" @close="() => show = false">
        <template #footer>
            <div class="flex p-3 justify-end items-center w-full border-t border-border-default">
                <Button :icon="Shirt" :label="$t('charactersTab.characterModal.manageSkins')" class="mr-auto" @click="manageSkins" />
                <Button variant="default" :label="$t('common.actions.close')" @click="show = false" />
            </div>
        </template>
        <template #header></template>

        <div v-if="selectedCostume" class="flex flex-col min-h-0 text-text-primary overflow-hidden">
            <div class="flex items-stretch border-b border-border-default shrink-0">
                <!-- [TODO] when clicked it shows full image -->
                <Image :src="imageUrl"
                    class="w-40 h-40 object-cover shrink-0 border-r border-border-default aspect-square"
                    skeleton
                    error-src="characters/standing/placeholder_character.png"
                    error-class="bg-text-primary" />

                <div class="flex-1 px-4 py-3 flex flex-col">
                    <div class="flex items-start justify-between gap-2">
                        <div>
                            <div class="flex items-baseline gap-2">
                                <h3 class="font-semibold text-base text-text-primary">{{ charName?.character }}</h3>
                                <span class="text-sm text-text-secondary">{{ charName?.costume }}</span>
                            </div>
                            <div class="flex flex-col tems-center gap-3 mt-1 text-xs text-text-secondary">
                                <span class="flex items-center gap-1">
                                    <Tag class="w-4 h-4"/>
                                    {{ Array.isArray(selectedCostume.id) ? selectedCostume.id.join(', ') : selectedCostume.id }}
                                </span>
                                <span v-if="selectedCostume.release_date" class="flex items-center gap-1">
                                    <Calendar class="w-4 h-4" />
                                    {{ new Date(selectedCostume.release_date).toLocaleDateString() }}
                                </span>
                                <!-- <span v-if="selectedCostume.is_collab"
                                    class="flex items-center gap-1 px-1.5 py-0.5 bg-accent-muted text-accent rounded text-xs font-medium">
                                    <Gem class="w-4 h-4" /> {{ $t('charactersTab.tags.collab') }}
                                </span> -->
                            </div>
                        </div>

                        <button @click="show = false"
                            class="text-text-secondary cursor-pointer hover:text-text-primary transition-colors p-1 rounded-sm hover:bg-state-hover"
                            :aria-label="$t('common.actions.close')">
                            <X class="w-4 h-4" />
                        </button>
                    </div>

                    <div class="flex gap-5 mt-3 flex-1 items-center">
                        <div>
                            <p class="text-base font-semibold leading-none">{{ enabledModsCount }}</p>
                            <p class="text-xs text-text-secondary mt-0.5">{{ $t('charactersTab.characterModal.enabledMods') }}</p>
                        </div>
                        <div>
                            <p class="text-base font-semibold leading-none">{{ installedMods.length }}</p>
                            <p class="text-xs text-text-secondary mt-0.5">{{ $t('charactersTab.characterModal.totalMods') }}</p>
                        </div>
                    </div>
                </div>
            </div>

            <div class="flex flex-col min-h-0 flex-1">
                <TabGroup :key="`${costumeIds.join(',')}:${initialTab ?? 'Standing'}`" :default-index="Object.keys(modsByType).indexOf(initialTab ?? 'Standing')">
                    <TabList class="flex flex-wrap shrink-0 items-center gap-1 px-3 py-2 border-b border-border-default" as="div">
                        <Tab v-for="(mods, type) in modsByType" :key="type" v-slot="{ selected }" as="template">
                            <button class="flex items-center gap-2 px-3 py-2 text-sm rounded-sm transition-colors cursor-pointer hover:bg-state-hover"
                                :class="selected ? 'bg-accent! text-text-on-accent font-medium' : 'text-text-secondary hover:text-text-primary'">
                                {{ $t(`charactersTab.modTypes.${type.toLowerCase()}`) }}
                                <span class="text-xs opacity-80">{{ mods.length }}</span>
                            </button>
                        </Tab>
                    </TabList>

                    <TabPanels as="div" class="min-h-0">
                        <TabPanel v-for="(mods, type) in modsByType" :key="type" class="flex flex-col h-100">
                            <div class="flex items-center justify-between gap-3 px-4 py-2 border-b border-border-default shrink-0">
                                <span class="text-sm text-text-secondary font-semibold">
                                    {{ $t('charactersTab.characterModal.enabledMods') }}: {{ mods.filter(m => m.enabled).length }}/{{ mods.length }}
                                </span>
                                <Button :icon="Columns3" :label="$t('charactersTab.characterModal.compareAll')"
                                    :disabled="isOpeningPreview || mods.length === 0" @click="openPreviewMod(mods)" variant="text" />
                            </div>
                            <div class="overflow-y-auto min-h-0 flex-1">
                                <div v-if="mods.length === 0" class="text-center py-12 px-4 text-text-secondary">
                                    <p class="text-sm font-medium mb-1">{{ $t('charactersTab.characterModal.noModsFound.title') }}</p>
                                    <p class="text-xs text-text-secondary">{{ $t('charactersTab.characterModal.noModsFound.description') }}</p>
                                </div>
                                <template v-else>
                                    <template v-for="entry in groupedDisplayByType[type]" :key="entry.key">
                                        <div v-if="entry.kind === 'single'"
                                            class="flex items-center gap-3 px-4 py-3 border-b border-border-default hover:bg-state-hover transition-colors">
                                            <Checkbox :model-value="entry.mod.enabled" @update:model-value="toggleMod(entry.mod)"
                                                :disabled="modsStore.isSyncing || busy || (!entry.mod.enabled && !isModEnableable(entry.mod))" class="shrink-0" />
                                            <button @click="openPreviewMod(entry.mod)" :disabled="isOpeningPreview"
                                                class="w-5 h-5 flex items-center justify-center shrink-0 cursor-pointer text-text-secondary hover:text-text-primary transition-colors disabled:opacity-50"
                                                :aria-label="$t('charactersTab.characterModal.previewMod')">
                                                <Eye class="w-5 h-5 shrink-0" />
                                            </button>
                                            <div class="flex-1 min-w-0">
                                                <p class="text-sm truncate" :class="entry.mod.enabled ? 'text-text-primary' : 'text-text-secondary'">{{ entry.mod.name }}</p>
                                                <p v-if="entry.mod.author" class="text-xs text-text-secondary mt-0.5">{{ entry.mod.author }}</p>
                                            </div>
                                            <Button
                                                variant="text"
                                                size="sm"
                                                :icon="Trash2"
                                                icon-class="text-error"
                                                class="shrink-0"
                                                :disabled="modsStore.isSyncing || busy"
                                                :aria-label="$t('charactersTab.characterModal.deleteFromLibrary')"
                                                :title="$t('charactersTab.characterModal.deleteFromLibrary')"
                                                @click.stop.prevent="deleteMods(entry.mod)"
                                            />
                                        </div>
                                        <div v-else class="border-b border-border-default">
                                            <div class="flex items-center gap-3 px-4 py-3 hover:bg-state-hover transition-colors">
                                                <Checkbox :model-value="entry.allEnabled" :indeterminate="entry.someEnabled && !entry.allEnabled"
                                                    @update:model-value="toggleGroup(entry)"
                                                    :disabled="modsStore.isSyncing || busy || (!entry.allEnabled && entry.enableableMods.length === 0)"
                                                    class="shrink-0" />
                                                <button @click="openPreviewMod(entry.mods)" :disabled="isOpeningPreview"
                                                    class="w-5 h-5 flex items-center justify-center shrink-0 cursor-pointer text-text-secondary hover:text-text-primary transition-colors disabled:opacity-50"
                                                    :aria-label="$t('charactersTab.characterModal.previewMod')">
                                                    <Eye class="w-5 h-5 shrink-0" />
                                                </button>
                                                <div class="flex-1 min-w-0">
                                                    <div class="flex items-center gap-2 min-w-0">
                                                        <p class="text-sm font-medium truncate" :class="entry.someEnabled ? 'text-text-primary' : 'text-text-secondary'">{{ entry.name }}</p>
                                                        <span class="shrink-0 px-1.5 py-0.5 rounded text-[11px] font-medium bg-surface-panel text-text-secondary border border-border-default">
                                                            {{ $t('charactersTab.characterModal.partsCount', { count: entry.mods.length }) }}
                                                        </span>
                                                        <span v-if="entry.someEnabled && !entry.allEnabled"
                                                            class="shrink-0 px-1.5 py-0.5 rounded text-[11px] font-medium bg-warning-bg text-warning">
                                                            {{ $t('charactersTab.characterModal.partialEnabled') }}
                                                        </span>
                                                    </div>
                                                    <p v-if="entry.author" class="text-xs text-text-secondary mt-0.5">{{ entry.author }}</p>
                                                </div>
                                                <button type="button"
                                                    class="w-7 h-7 flex items-center justify-center shrink-0 rounded-sm cursor-pointer text-text-secondary hover:text-text-primary hover:bg-state-hover transition-colors"
                                                    :aria-expanded="Boolean(expandedGroups[entry.id])"
                                                    :aria-label="expandedGroups[entry.id] ? $t('charactersTab.characterModal.collapseParts') : $t('charactersTab.characterModal.expandParts')"
                                                    :title="expandedGroups[entry.id] ? $t('charactersTab.characterModal.collapseParts') : $t('charactersTab.characterModal.expandParts')"
                                                    @click="toggleGroupExpanded(entry.id)">
                                                    <ChevronDown v-if="expandedGroups[entry.id]" class="w-4 h-4" />
                                                    <ChevronRight v-else class="w-4 h-4" />
                                                </button>
                                                <Button
                                                    variant="text"
                                                    size="sm"
                                                    :icon="Trash2"
                                                    icon-class="text-error"
                                                    class="shrink-0"
                                                    :disabled="modsStore.isSyncing || busy"
                                                    :aria-label="$t('charactersTab.characterModal.deleteFromLibrary')"
                                                    :title="$t('charactersTab.characterModal.deleteFromLibrary')"
                                                    @click.stop.prevent="deleteMods(entry.mods)"
                                                />
                                            </div>
                                            <div v-if="expandedGroups[entry.id]" class="bg-surface-panel/40 border-t border-border-default">
                                                <div v-for="part in entry.mods" :key="part.name"
                                                    class="flex items-center gap-3 pl-9 pr-4 py-2 border-b last:border-b-0 border-border-default/60 hover:bg-state-hover transition-colors">
                                                    <Checkbox :model-value="part.enabled" @update:model-value="toggleMod(part)"
                                                        :disabled="modsStore.isSyncing || busy || (!part.enabled && !isModEnableable(part))" class="shrink-0" />
                                                    <button @click="openPreviewMod(part)" :disabled="isOpeningPreview"
                                                        class="w-5 h-5 flex items-center justify-center shrink-0 cursor-pointer text-text-secondary hover:text-text-primary transition-colors disabled:opacity-50"
                                                        :aria-label="$t('charactersTab.characterModal.previewMod')">
                                                        <Eye class="w-4 h-4 shrink-0" />
                                                    </button>
                                                    <div class="flex-1 min-w-0 flex items-center gap-2">
                                                        <span v-if="part.modGroup" class="shrink-0 text-[11px] font-mono px-1.5 py-0.5 rounded bg-surface-card text-text-secondary border border-border-default">
                                                            {{ part.modGroup.partIndex + 1 }}/{{ part.modGroup.partCount }}
                                                        </span>
                                                        <p class="text-xs truncate" :class="part.enabled ? 'text-text-primary' : 'text-text-secondary'">{{ part.name }}</p>
                                                    </div>
                                                    <Button
                                                        variant="text"
                                                        size="sm"
                                                        :icon="Trash2"
                                                        icon-class="text-error"
                                                        class="shrink-0"
                                                        :disabled="modsStore.isSyncing || busy"
                                                        :aria-label="$t('charactersTab.characterModal.deleteFromLibrary')"
                                                        :title="$t('charactersTab.characterModal.deleteFromLibrary')"
                                                        @click.stop.prevent="deleteMods(part)"
                                                    />
                                                </div>
                                            </div>
                                        </div>
                                    </template>
                                </template>
                            </div>
                        </TabPanel>
                    </TabPanels>
                </TabGroup>
            </div>
        </div>
    </Modal>
</template>
