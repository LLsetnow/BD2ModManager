import assert from 'node:assert/strict'
import test from 'node:test'
import { createCatalogRefreshQueue } from '../src/utils/catalogRefresh.ts'

test('refresh waits for installation, reloads visible list, then syncs', async () => {
    const done = Promise.withResolvers()
    const calls = []
    const request = createCatalogRefreshQueue(
        async () => { calls.push('update'); await done.promise },
        async () => { calls.push('reload') },
        () => calls.push('sync'),
    )
    const result = request()
    await new Promise(resolve => setImmediate(resolve))
    assert.deepEqual(calls, ['update'])
    done.resolve()
    await result
    assert.deepEqual(calls, ['update', 'reload', 'sync'])
})

test('multiple folder-change requests coalesce after an in-flight refresh', async () => {
    const done = Promise.withResolvers()
    const calls = []
    let attempts = 0
    const request = createCatalogRefreshQueue(
        async () => { calls.push('update'); if (++attempts === 1) await done.promise },
        async () => { calls.push('reload') },
        () => calls.push('sync'),
    )
    const result = request()
    await new Promise(resolve => setImmediate(resolve))
    assert.equal(request(), result)
    assert.equal(request(), result)
    done.resolve()
    await result
    assert.deepEqual(calls, ['update','reload','sync','update','reload','sync'])
})

test('failure still reloads the safe fallback and the next request can retry', async () => {
    let attempts = 0, reloads = 0, syncs = 0
    const request = createCatalogRefreshQueue(
        async () => { if (++attempts === 1) throw new Error('offline') },
        async () => { reloads++ },
        () => syncs++,
    )
    await assert.rejects(request(), /offline/)
    assert.equal(reloads, 1)
    assert.equal(syncs, 0)
    await request()
    assert.equal(reloads, 2)
    assert.equal(syncs, 1)
})
