import { readFileSync, writeFileSync, mkdirSync, existsSync } from 'node:fs'
import { resolve, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const sources = resolve(root, process.env.BD2_PLUGIN_ROOT || '../BrownDustPlugin/plugins')
const index = resolve(root, 'plugins.json')
const read = path => readFileSync(path, 'utf8')
function emit(path, content) {
    mkdirSync(dirname(path), { recursive: true })
    if (!existsSync(path) || read(path) !== content) writeFileSync(path, content)
}

// Only trusted source checkouts participate in compilation. Never load JS from game folders.
export function preparePages() {
    const inputs = [index]
    const messages = {}
    const ids = new Set(), routes = new Set()
    const entries = JSON.parse(read(index)).map(name => {
        if (!/^[A-Za-z][A-Za-z0-9_]+$/.test(name)) throw Error('Invalid plugin directory')
        const dir = resolve(sources, name, 'manager')
        const meta = resolve(dir, 'manifest.json'), page = resolve(dir, 'Page.vue')
        const dictionary = resolve(dir, 'messages.json')
        inputs.push(meta, page, dictionary)
        const manifest = JSON.parse(read(meta))
        const { id, route, color } = manifest
        if (![id, route].every(key => typeof key === 'string' && /^[a-z][a-z0-9-]*$/.test(key))
            || ids.has(id) || routes.has(route) || !/^#[0-9a-f]{6}$/i.test(color))
            throw Error('Invalid or duplicate plugin manifest: ' + name)
        const locales = JSON.parse(read(dictionary))
        const source = read(page)
        const references = [...source.matchAll(/['"]([a-zA-Z0-9]+)\.(\w+)['"]/g)]
            .filter(([, namespace]) => namespace === manifest.namespace)
            .map(([, , key]) => key)
        const keys = JSON.stringify(Object.keys(locales.en_US).sort())
        for (const locale of ['en_US', 'zh_CN', 'zh_TW', 'ja_JP', 'ko_KR', 'pt_BR']) {
            const values = locales[locale]
            const group = messages[locale] ??= {}
            if (!values || keys !== JSON.stringify(Object.keys(values).sort()) ||
                !/^[a-z][a-zA-Z0-9]+$/.test(manifest.namespace) || manifest.namespace in group)
                throw Error('Invalid plugin translations: ' + name + '/' + locale)
            for (const key of references) {
                if (typeof values[key] !== 'string' || !values[key].trim())
                    throw Error('Missing translation: ' + name + '/' + locale + '/' + key)
            }
            group[manifest.namespace] = values
        }
        ids.add(id)
        routes.add(route)
        emit(resolve(root, 'src/pages/generated-plugins', id + '.vue'), source)
        return '    { ' + JSON.stringify({ ...manifest, name }).slice(1, -1) +
            ", component: () => import('./" + id + ".vue') },"
    })
    emit(resolve(root, 'src/pages/generated-plugins/index.ts'),
        'export const plugins = [\n' + entries.join('\n') + '\n] as const\n')
    emit(resolve(root, 'src/pages/generated-plugins/messages.json'), JSON.stringify(messages))
    return inputs
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) preparePages()
