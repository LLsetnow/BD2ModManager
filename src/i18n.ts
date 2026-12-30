import messages from './pages/generated-plugins/messages.json'
import { createI18n } from 'vue-i18n'
import en_US from './locales/en-US.json'
import pt_BR from './locales/pt-BR.json'
import zh_CN from './locales/zh-CN.json'
import zh_TW from './locales/zh-TW.json'
import ja_JP from './locales/ja-JP.json'
import ko_KR from './locales/ko-KR.json'

export const i18n = createI18n({
    legacy: false,
    locale: 'zh_CN',
    fallbackLocale: 'en_US',
    messages: {
        en_US: { ...en_US, ...messages.en_US },
        zh_CN: { ...zh_CN, ...messages.zh_CN },
        zh_TW: { ...zh_TW, ...messages.zh_TW },
        ja_JP: { ...ja_JP, ...messages.ja_JP },
        ko_KR: { ...ko_KR, ...messages.ko_KR },
        pt_BR: { ...pt_BR, ...messages.pt_BR }
    }
})
