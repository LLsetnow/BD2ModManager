import * as vue from 'vue'
import * as vue_router from 'vue-router'
import * as vue_i18n from 'vue-i18n'
import * as pinia from 'pinia'
import * as core from '@tauri-apps/api/core'
import { Heart, Shirt, RefreshCw, Search, SlidersHorizontal, ArrowRight } from '@lucide/vue'
import * as game from '../stores/game'
import * as characters from '../stores/characters'
import * as notification from '../stores/notification'
import * as datingInteractions from '../stores/datingInteractions'
import * as mods from '../stores/mods'
import * as errors from '../utils/errors'
import * as formatCharName from '../utils/formatCharName'
import * as modGrouping from '../utils/modGrouping'
import Image from '../components/common/Image.vue'
import ToggleSwitch from '../components/common/ToggleSwitch.vue'
import CharacterModal from '../pages/characters/modals/CharacterModal.vue'
import { i18n } from '../i18n'
import messages from '../pages/generated-plugins/messages.json'
import type { plugins } from '../pages/generated-plugins'

// ABI 1 uses the running app's single instances of Vue, Pinia, router and i18n.
const sdk = {
    vue, vue_router, vue_i18n, pinia, core, game, characters, notification, datingInteractions,
    mods, errors, formatCharName, modGrouping, Image, ToggleSwitch, CharacterModal,
    icons: { Heart, Shirt, RefreshCw, Search, SlidersHorizontal, ArrowRight }
}
type Entry = typeof plugins[number]
type Update = {
    digest: string
    version: string
    namespace: string
    messages: Record<string, Record<string, string>>
}

function newer(candidate: string, current: string) {
    const parts = current.split('.').map(Number)
    for (const [i, value] of candidate.split('.').map(Number).entries()) {
        if (value !== parts[i]) return value > parts[i]
    }
    return false
}

function loadCss(url: string, link: HTMLLinkElement) {
    return new Promise<void>((resolve, reject) => {
        link.rel = 'stylesheet'
        link.href = url
        link.onload = () => resolve()
        link.onerror = () => reject(new Error('Page stylesheet unavailable'))
        document.head.append(link)
    })
}

// A fresh loader per visit keeps live editing sessions on their original revision.
export function pluginRoute(entry: Entry) {
    return vue.defineComponent({
        name: 'PluginPageHost',
        setup() {
            const link = document.createElement('link')
            let disposed = false
            const restore = () => {
                link.remove()
                for (const [locale, group] of Object.entries(messages)) {
                    i18n.global.mergeLocaleMessage(locale, { [entry.namespace]: group[entry.namespace] })
                }
            }
            vue.onUnmounted(() => { disposed = true; restore() })
            const page = vue.defineAsyncComponent(async () => {
                try {
                    const update = await core.invoke<Update | null>('plugin_page', { plugin: entry.id })
                    if (disposed || !update || update.namespace !== entry.namespace ||
                        !newer(update.version, entry.pageVersion)) return entry.component()
                    const base = core.convertFileSrc(entry.id, 'bd2page') + '/' + update.digest
                    const [module] = await Promise.all([
                        import(/* @vite-ignore */ base + '/page.js'),
                        loadCss(base + '/page.css', link)
                    ])
                    if (disposed) return entry.component()
                    const component = module.default(sdk)
                    if (typeof component?.setup !== 'function') throw new Error('Invalid page entry')
                    for (const [locale, group] of Object.entries(messages)) {
                        const strings = update.messages[locale]
                        if (!strings || Object.keys(group[entry.namespace]).some(key => !strings[key]))
                            throw new Error('Incomplete translations')
                        i18n.global.mergeLocaleMessage(locale, { [entry.namespace]: strings })
                    }
                    return component
                } catch (error) {
                    if (!disposed) restore()
                    console.warn('Using bundled plugin page', entry.id, error)
                    return entry.component()
                }
            })
            return () => vue.h(page, { class: 'plugin-page' })
        }
    })
}
