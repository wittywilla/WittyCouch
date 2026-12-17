// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { BITRATE, defaultBitrate, FPS, HEIGHTS, loadPrefs, PREF_KEY, savePrefs, widthFor } from '../src/prefs.ts'

const memory = (initial) => {
  const m = new Map(initial ? [[PREF_KEY, initial]] : [])
  return { getItem: (k) => m.get(k) ?? null, setItem: (k, v) => void m.set(k, v), m }
}

test('the first choice suits the screen, up to 1080 at 60', () => {
  assert.deepEqual(loadPrefs(1080, 1, memory()), { height: 1080, fps: 60, bitrate: 20000 })
  assert.deepEqual(loadPrefs(2160, 1, memory()), { height: 1080, fps: 60, bitrate: 20000 })
  assert.deepEqual(loadPrefs(600, 1, memory()), { height: 720, fps: 60, bitrate: 10000 })
  assert.deepEqual(loadPrefs(540, 2, memory()), { height: 1080, fps: 60, bitrate: 20000 })
  assert.deepEqual(loadPrefs(1080, 1, null), { height: 1080, fps: 60, bitrate: 20000 }, 'a frame with no storage')
})

test('what was chosen is remembered, and nonsense is not', () => {
  const s = memory()
  savePrefs({ height: 1440, fps: 120, bitrate: 60000 }, s)
  assert.deepEqual(loadPrefs(1080, 1, s), { height: 1440, fps: 120, bitrate: 60000 })
  for (const bad of ['{', 'null', '{"height":99,"fps":60,"bitrate":20000}', '{"height":1080,"fps":61,"bitrate":20000}', '{"height":1080,"fps":60,"bitrate":1}', '{"height":1080,"fps":60,"bitrate":999999999}']) {
    assert.deepEqual(loadPrefs(1080, 1, memory(bad)), { height: 1080, fps: 60, bitrate: 20000 }, bad)
  }
  assert.doesNotThrow(() => savePrefs({ height: 720, fps: 30, bitrate: 7000 }, { getItem: () => null, setItem: () => { throw new Error('full') } }))
})

test('the bitrate follows the size and the rate', () => {
  assert.equal(defaultBitrate(1080, 60), 20000)
  assert.equal(defaultBitrate(1080, 120), 30000)
  assert.equal(defaultBitrate(1080, 30), 14000)
  assert.equal(defaultBitrate(2160, 60), 80000)
  for (const h of HEIGHTS) for (const f of FPS) assert.ok(defaultBitrate(h, f) >= BITRATE.min && defaultBitrate(h, f) <= BITRATE.max, `${h}p${f}`)
})

test('the width follows the screen\'s shape, evenly', () => {
  assert.equal(widthFor(1080, 1920, 1080), 1920)
  assert.equal(widthFor(1080, 800, 800), 1350, 'never narrower than 5:4')
  assert.equal(widthFor(720, 5000, 1000), 2592, 'never wider than 3.6:1')
  for (const [w, h] of [[1366, 768], [1440, 900], [2560, 1080]]) assert.equal(widthFor(1080, w, h) % 2, 0)
})
