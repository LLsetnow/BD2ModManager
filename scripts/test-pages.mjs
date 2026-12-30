import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, writeFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import assert from 'node:assert/strict'
import * as vue from 'vue'

const dir = mkdtempSync(resolve(tmpdir(), 'bd2-pages-'))
const key = resolve(dir, 'test.key')
const env = { ...process.env, TAURI_SIGNING_PRIVATE_KEY_PASSWORD: randomUUID() }
delete env.TAURI_SIGNING_PRIVATE_KEY
delete env.TAURI_SIGNING_PRIVATE_KEY_PATH
function signer(...args) {
    execFileSync(process.execPath, ['node_modules/@tauri-apps/cli/tauri.js', 'signer', ...args],
        { env, stdio: ['ignore','ignore','inherit'] })
}
try {
    execFileSync(process.execPath, ['scripts/build-pages.mjs', dir], { stdio: 'inherit' })
    signer('generate', '--ci', '-p', env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD, '-w', key)
    for (const id of ['skins', 'dating', 'skin-mappings']) {
        const path = resolve(dir, id)
        const page = JSON.parse(readFileSync(path + '.json', 'utf8'))
        if (id !== 'skin-mappings') {
            const factory = await import('data:text/javascript;base64,' + Buffer.from(page.module).toString('base64'))
            const component = factory.default({ vue })
            assert.equal(typeof component.setup, 'function')
            assert.ok(page.css.includes(component.__scopeId))
        }
        signer('sign', '-f', key, path + '.json')
        page.version = '9999.0.0'
        writeFileSync(path + '.new', JSON.stringify(page))
        signer('sign', '-f', key, path + '.new')
    }
    execFileSync('cargo', ['test', '--offline', '--lib', 'plugin_pages::tests::signed_update', '--', '--ignored'],
        { stdio: 'inherit', cwd: 'src-tauri', env: { ...process.env, BD2_TEST_PAGES: dir } })
} finally {
    rmSync(dir, { recursive: true, force: true })
}
