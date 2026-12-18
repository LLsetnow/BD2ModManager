import { build } from 'vite'
import vue from '@vitejs/plugin-vue'
import tailwind from '@tailwindcss/vite'
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { resolve, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'
import { preparePages } from './plugin-pages.mjs'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const sources = resolve(root, process.env.BD2_PLUGIN_ROOT || '../BrownDustPlugin/plugins')
const out = resolve(root, process.argv[2] || 'dist-pages')
const read = path => JSON.parse(readFileSync(path, 'utf8'))
preparePages()
mkdirSync(out, { recursive: true })
for (const name of read(resolve(root, 'plugins.json'))) {
    const dir = resolve(sources, name, 'manager')
    const { id, pageVersion: version, namespace } = read(resolve(dir, 'manifest.json'))
    if (!/^\d+\.\d+\.\d+$/.test(version)) throw Error('Missing pageVersion for ' + id)
    const { mappingVersion } = read(resolve(dir, 'manifest.json'))
    if (mappingVersion) {
        const settings = read(resolve(dir, '../data/costume-skins-default.json'))
        writeFileSync(resolve(out, 'skin-mappings.json'), JSON.stringify({
            schema: 1, id: 'skin-mappings', version: mappingVersion, namespace: 'mappings', settings
        }))
    }
    const entry = resolve(root, 'src/pages/generated-plugins', id + '.vue')
    const result = await build({
        root, configFile: false, publicDir: false, plugins: [vue(), tailwind()],
        build: {
            write: false, target: 'es2020', minify: false,
            lib: { entry, name: 'Page', formats: ['iife'] },
            rollupOptions: {
                external: source => !source.startsWith('\0') && (
                    source.startsWith('../') || ['vue', 'pinia', 'vue-i18n', 'vue-router', '@lucide/vue', '@tauri-apps/api/core'].includes(source)
                ),
                output: {
                    globals: source => 'sdk.' + (source === '@lucide/vue' ? 'icons' : source.replaceAll('\\', '/').split('/').pop()).replace('.vue', '').replaceAll('-', '_'),
                    interop: 'default',
                }
            }
        }
    })
    const files = result[0].output
    const code = files.find(file => file.type === 'chunk').code
    const css = files.filter(file => file.fileName.endsWith('.css')).map(file => file.source).join('\n')
    if (!css || !code.includes('var Page =')) throw Error('Incomplete page ' + id)
    const page = {
        schema: 1, id, version, namespace,
        module: 'export default function createPage(sdk) {\n' + code + '\nreturn Page;\n}',
        css, messages: read(resolve(dir, 'messages.json')),
    }
    writeFileSync(resolve(out, id + '.json'), JSON.stringify(page))
}
