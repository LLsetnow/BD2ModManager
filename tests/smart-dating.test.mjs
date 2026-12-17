import test from 'node:test'
import assert from 'node:assert/strict'
import { groupDatingChoices, smartDatingChoices } from '../src/utils/modGrouping.ts'

const a = { name: 'A', enabled: false, errors: [], modGroup: { id: 'pair', partIndex: 0, partCount: 2 } }
const b = { ...a, name: 'B', modGroup: { ...a.modGroup, partIndex: 1 } }
const bad = { ...b, errors: ['Invalid'] }
const on = { ...a, enabled: true }
const single = { name: 'single', enabled: false, errors: [] }
const select = (mods, pending = new Map()) => smartDatingChoices(groupDatingChoices(mods), pending)
test('select both parts in order', () => assert.deepEqual(select([b, a]), [[a, b]]))
test('skip broken pair', () => assert.deepEqual(select([a, bad]), []))
test('skip missing member', () => assert.deepEqual(select([a]), []))
test('choose next usable option', () => assert.deepEqual(select([a, bad, single]), [[single]]))
test('complete existing set', () => assert.deepEqual(select([single, on, b]), [[on, b]]))
test('leave broken active set alone', () => assert.deepEqual(select([on, bad, single]), []))
test('respect pending selections', () => assert.deepEqual(select([a, bad, single], new Map([['A', a]])), []))
test('avoid mixing active sets', () => assert.deepEqual(select([on, b, {...single, enabled: true}]), []))
