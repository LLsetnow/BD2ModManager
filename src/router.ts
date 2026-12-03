import { createMemoryHistory, createRouter } from 'vue-router'
import ModsTab from './pages/mods/ModsTab.vue'
import CharactersTab from './pages/characters/CharactersTab.vue'
import SettingsTab from './pages/settings/SettingsTab.vue'
import ProfilesTab from './pages/profiles/ProfilesTab.vue'
import ModLoaderTab from './pages/mod-loader/ModLoaderTab.vue'
import ScenesTab from './pages/scenes/ScenesTab.vue'
import NpcsTab from './pages/npcs/NpcsTab.vue'

import InteractionsTab from './pages/interactions/InteractionsTab.vue'
import SkinsTab from './pages/skins/SkinsTab.vue'
import { useGameStore } from './stores/game'

const routes = [
    { name: 'skins', path: '/skins', component: SkinsTab },
    { name: 'interactions', path: '/interactions', component: InteractionsTab },
    {
        path: '/',
        redirect: '/mods'
    },
    {
        name: 'mods',
        path: '/mods',
        component: ModsTab
    },
    {
        name: 'characters',
        path: '/characters',
        component: CharactersTab
    },
    {
        name: 'scenes',
        path: '/scenes',
        component: ScenesTab
    },
    {
        name: 'npcs',
        path: '/npcs',
        component: NpcsTab
    },
    {
        name: 'profiles',
        path: '/profiles',
        component: ProfilesTab
    },
    {
        name: 'mod-loader',
        path: '/mod-loader',
        component: ModLoaderTab
    },
    {
        name: 'settings',
        path: '/settings',
        component: SettingsTab,
        meta: { title: 'Settings' }
    }
]

const router = createRouter({
    history: createMemoryHistory(),
    routes
})

router.beforeEach(async to => {
    const plugin = to.name === 'skins' ? 'skins' : to.name === 'interactions' ? 'dating' : null
    if (!plugin) return
    const game = useGameStore()
    if (!game.bundledPluginUpdates) await game.refreshPluginStatuses()
    if (!game.bundledPluginUpdates?.[plugin].installed) return { name: 'mod-loader' }
})

export default router
