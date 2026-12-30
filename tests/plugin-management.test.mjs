import test from 'node:test'
import assert from 'node:assert/strict'
import { brownDustXReleases } from '../src/utils/brownDustX.ts'
import { listenerScope } from '../src/utils/listenerScope.ts'

function release(version) {
    const tag_name = 'v' + version
    const assets = ['.zip', '.zip.sig'].map(ext => {
        const name = 'BrownDustX-' + version + ext
        return { name, browser_download_url: 'https://github.com/LLsetnow/BrownDustPlugin/releases/download/' + tag_name + '/' + name }
    })
    return { tag_name, assets, draft: false, prerelease: false }
}

test('manual BrownDustX selection mirrors signed update selection and numeric ordering', () => {
    const missing = release('2.42.0')
    missing.assets.pop()
    const mismatch = release('2.42.1')
    mismatch.assets[1].browser_download_url = 'https://example.invalid/other.sig'
    const rows = brownDustXReleases([
        release('2.41.13.1-integrated'), release('2.41.9'), missing, mismatch,
        release('2.41.13.1'), release('2.41.13'), release('18446744073709551616.0.0'),
        { ...release('2.50.0'), draft: true }, { ...release('2.51.0'), prerelease: true },
    ])
    assert.deepEqual(rows.map(row => row.version), ['v2.41.13.1', 'v2.41.13', 'v2.41.9'])
})

test('late listeners cannot handle drops after leaving or replacing a page', async () => {
    const scope = listenerScope()
    const first = Promise.withResolvers()
    const released = []
    let old, current
    const pending = scope.start(active => { old = active; return first.promise })
    scope.stop()
    await scope.start(async active => { current = active; return () => released.push(2) })
    first.resolve(() => released.push(1))
    await pending
    assert.equal(old(), false)
    assert.equal(current(), true)
    assert.deepEqual(released, [1])
    scope.stop()
    scope.stop()
    assert.equal(current(), false)
    assert.deepEqual(released, [1, 2])
})
