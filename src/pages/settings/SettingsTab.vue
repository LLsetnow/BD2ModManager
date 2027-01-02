<script setup lang="ts">
import { Tab, TabGroup, TabList, TabPanels } from '@headlessui/vue';
import { CircleArrowUp, Monitor, Settings, SlidersHorizontal } from '@lucide/vue';
import { useEventListener } from '@vueuse/core'
import { useHeader } from '../../composables/useHeader'
import { computed, nextTick, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { useRoute } from 'vue-router';
import GeneralTab from './tabs/GeneralTab.vue';
import InterfaceTab from './tabs/InterfaceTab.vue';
import UpdateTab from './tabs/UpdateTab.vue';
import AdvancedTab from './tabs/AdvancedTab.vue';
import { useDev } from '../../composables/useDev.ts';


const { t } = useI18n()
const route = useRoute()
useHeader({ title: computed(() => t('sidebar.tabs.settings')) })

const tabOrder = ['general', 'interface', 'updates', 'advanced'] as const
const selectedIndex = ref(0)

function syncTabFromRoute() {
    const tab = typeof route.query.tab === 'string' ? route.query.tab : ''
    const idx = tabOrder.indexOf(tab as (typeof tabOrder)[number])
    if (idx !== -1) selectedIndex.value = idx
}

watch(() => route.query.tab, syncTabFromRoute, { immediate: true })
watch(() => route.hash, (hash) => {
    if (hash) {
        void nextTick(() => document.getElementById(hash.slice(1))?.scrollIntoView({ behavior: 'smooth', block: 'center' }))
    }
}, { immediate: true })

const tabs = computed(() => [{
    label: t(`settingsTab.general.label`),
    value: 'general',
    icon: Settings,
}, {
    label: t('settingsTab.interface.label'),
    value: 'interface',
    icon: Monitor
}, {
    label: t('settingsTab.updates.label'),
    value: 'updates',
    icon: CircleArrowUp
}, {
    label: t('settingsTab.advanced.label'),
    value: 'advanced',
    icon: SlidersHorizontal
}
])

const {
    isDev,
    setDevMode
} = useDev()

let pKey = ref('')

const sequence = 'iambruhnn'
useEventListener(document, 'keydown', event => {
    if (event.target instanceof HTMLElement && event.target.closest('input, textarea, [contenteditable]')) return
    pKey.value = event.key === sequence[pKey.value.length] ? pKey.value + event.key : ''
    if (pKey.value === sequence) {
        setDevMode(!isDev.value)
        pKey.value = ''
    }
})
</script>

<template>
    <div class="text-text-primary h-full overflow-y-auto flex flex-col w-full">
        <TabGroup :selectedIndex="selectedIndex" @change="selectedIndex = $event">
            <div class="relative flex flex-col px-4 py-2">
                <TabList class="flex flex-wrap gap-1 border-b border-border-default pb-2">
                    <Tab v-for="tab in tabs" as="template" :key="tab.value" v-slot="{ selected }">
                        <button class="
                        px-4 py-2
                        text-center
                        rounded-control
                        transition-colors
                        text-sm
                        cursor-pointer
                        ring-0 ring-transparent
                        hover:bg-state-hover
                        flex gap-1.5 items-center"
                            :class="{ 'bg-accent-muted! text-text-primary font-medium': selected, 'text-text-secondary': !selected }">
                            <component v-if="tab.icon" :is="tab.icon" class="w-[1.25em] h-[1.25em]" />
                            {{ tab.label }}
                        </button>
                    </Tab>
                </TabList>
            </div>
            <TabPanels class="flex-1 px-4 pt-2 pb-6 w-full">
                <GeneralTab />
                <InterfaceTab />
                <UpdateTab />
                <AdvancedTab />
            </TabPanels>
        </TabGroup>
    </div>
</template>

<style scoped></style>
