import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import type { Character, NameLocale } from '../stores/characters'
import { usePreferencesStore } from '../stores/preferences'

export function useLang() {
    const { locale } = useI18n()
    const preferencesStore = usePreferencesStore()
    return computed((): NameLocale => {
        if (preferencesStore.forceEnglishNames) return 'en'
        switch (locale.value) {
            case 'zh_CN': return 'cn'
            case 'zh_TW': return 'tw'
            case 'ja_JP': return 'jp'
            case 'ko_KR': return 'kr'
            default: return 'en'
        }
    })
}

export function formatCharName(costume: Character, lang: NameLocale): string {
    return `${costume.character_name[lang] ?? costume.character_name.en} - ${costume.costume_name[lang] ?? costume.costume_name.en}`
}

export function getCharName(costume: Character, lang: NameLocale): { character: string; costume: string } {
    return {
        character: costume.character_name[lang] ?? costume.character_name.en,
        costume: costume.costume_name[lang] ?? costume.costume_name.en
    }
}