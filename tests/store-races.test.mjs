import test from 'node:test'
import assert from 'node:assert/strict'
import { createServer } from 'vite'
import { createPinia, disposePinia, setActivePinia } from 'pinia'

// Run the actual Pinia stores. Only the desktop transport and display services are mocked.
async function setup(t, invoke) {
    const mocks = new Map([
        ['./logging', 'export const useLoggingStore = () => ({ logError() {} })'],
        ['./notification', 'export const useNotificationStore = () => ({ add() {} })'],
        ['../i18n', 'export const i18n = { global: { t: key => key } }'],
    ])
    const pinia = createPinia()
    setActivePinia(pinia)
    const server = await createServer({
        configFile: false,
        appType: 'custom',
        server: { middlewareMode: true, hmr: false, watch: null },
        optimizeDeps: { noDiscovery: true },
        plugins: [{
            name: 'mock-desktop',
            enforce: 'pre',
            resolveId(id) { if (mocks.has(id)) return '\0fixture:' + id },
            load(id) { if (id.startsWith('\0fixture:')) return mocks.get(id.slice(9)) },
        }],
    })
    globalThis.window = { __TAURI_INTERNALS__: { invoke } }
    t.after(async () => {
        disposePinia(pinia)
        delete globalThis.window
        await server.close()
    })
    const { useSettingsStore } = await server.ssrLoadModule('/src/stores/settings.ts')
    const { useGameStore } = await server.ssrLoadModule('/src/stores/game.ts')
    const { useDatingInteractionsStore } = await server.ssrLoadModule('/src/stores/datingInteractions.ts')
    const { useCharactersStore } = await server.ssrLoadModule("/src/stores/characters.ts")
    return { preferences: useSettingsStore(), useGameStore, useDatingInteractionsStore, useCharactersStore }
}

test('late settings and version replies cannot replace the selected installation', async t => {
    const oldSettings = Promise.withResolvers()
    const oldVersion = Promise.withResolvers()
    const replies = [oldSettings.promise, { gameDirectory: 'pc' }, { gameDirectory: 'pc2' }]
    const versions = [oldVersion.promise, '2.0', '2.0']
    const { preferences, useGameStore } = await setup(t, async command => {
        if (command === 'get_settings') return replies.shift()
        if (command === 'get_game_version') return versions.shift()
        if (command === 'get_configmanager_version') throw new Error('fixture unavailable')
        return null
    })
    const first = preferences.loadSettings()
    await preferences.loadSettings()
    const game = useGameStore()
    await preferences.loadSettings()
    await game.refresh()
    oldSettings.resolve({ gameDirectory: 'gpg' })
    oldVersion.resolve('1.0')
    await first
    await new Promise(resolve => setImmediate(resolve))
    assert.equal(preferences.settings.gameDirectory, 'pc2')
    assert.equal(game.gameVersion, '2.0')
    assert.equal(game.configurationManagerVersion, null)
})

test('dating drafts and queued saves are discarded on game folder changes', async t => {
    let folder = 'pc'
    const pending = Promise.withResolvers()
    const saved = []
    const { preferences, useDatingInteractionsStore } = await setup(t, async (command, args) => {
        if (command === 'get_settings') return { gameDirectory: folder }
        if (command === 'get_local_interactions') {
            return { settingsPath: folder + '/settings.json', settings: { enabled: true, scenes: [] } }
        }
        if (command === 'save_local_interactions') {
            saved.push(args)
            return pending.promise
        }
        return null
    })
    await preferences.loadSettings()
    const dating = useDatingInteractionsStore()
    await dating.load()
    const first = dating.save()
    const second = dating.save()
    folder = 'pc2'
    await preferences.loadSettings()
    pending.resolve()
    await Promise.all([first, second])
    assert.deepEqual(saved.map(item => item.expectedSettingsPath), ['pc/settings.json'])
    assert.equal(dating.settings, undefined)
    await dating.ensureLoaded()
    assert.equal(dating.status.settingsPath, 'pc2/settings.json')
})

test('late character catalog load cannot overwrite a refreshed list', async t => {
    const stale = Promise.withResolvers()
    const fresh = { characters: [{ id: "003393" }, { id: "060707" }], dating: {} }
    let calls = 0
    const { useCharactersStore } = await setup(t, async command => {
        if (command === 'get_characters') return ++calls === 1 ? stale.promise : fresh
        return null
    })
    const store = useCharactersStore()
    const first = store.loadCharacters()
    await store.loadCharacters()
    stale.resolve({ characters: [{ id: "old" }], dating: {} })
    await first
    assert.equal(store.characters.length, 2)
    assert.ok(store.getCharacterById("003393"))
    assert.ok(store.getCharacterById("060707"))
    assert.equal(store.getCharacterById("old"), null)
})
