import test from 'node:test'
import assert from 'node:assert/strict'
import { inferChannelFromPath } from '../src/utils/gameChannel.ts'

test('recognizes all three official installation paths', () => {
  assert.equal(inferChannelFromPath('D:/games/BrownDust2_10000001'), 'gpg')
  assert.equal(inferChannelFromPath('F:\\Neowiz\\BrownDust2_10000002'), 'pc')
  assert.equal(inferChannelFromPath('E:\\Neowiz\\BrownDust2_10000003'), 'pc2')
})

test('handles trailing slashes/case and does not infer from a parent name', () => {
  assert.equal(inferChannelFromPath(' E:/Neowiz/BROWNDUST2_10000003/ '), 'pc2')
  assert.equal(inferChannelFromPath('E:/backup-10000003/BrownDust II'), 'pc')
  assert.equal(inferChannelFromPath(null), 'pc')
  assert.equal(inferChannelFromPath('E:/Neowiz/BrownDust2_10000004'), 'pc')
})
