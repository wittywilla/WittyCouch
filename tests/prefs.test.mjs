// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { BITRATE, choose, defaultBitrate, FPS, HEIGHTS, suitedPrefs, toSettings, widthFor } from '../src/prefs.ts'

test('with nothing chosen the choice suits the screen, up to 1080 at 60', () => {
  assert.deepEqual(suitedPrefs(1080, 1), { height: 1080, fps: 60, bitrate: 20000 })
  assert.deepEqual(suitedPrefs(2160, 1), { height: 1080, fps: 60, bitrate: 20000 })
  assert.deepEqual(suitedPrefs(600, 1), { height: 720, fps: 60, bitrate: 10000 })
  assert.deepEqual(suitedPrefs(540, 2), { height: 1080, fps: 60, bitrate: 20000 })
  assert.deepEqual(choose(undefined, suitedPrefs(1080, 1)), suitedPrefs(1080, 1))
  assert.deepEqual(choose({}, suitedPrefs(600, 1)), suitedPrefs(600, 1))
})

test('what the module says the person chose is used, and nonsense is not', () => {
  const base = suitedPrefs(1080, 1)
  assert.deepEqual(choose({ playHeight: 1440, playFrameRate: 120, playBitrate: 60000 }, base), { height: 1440, fps: 120, bitrate: 60000 })
  assert.deepEqual(choose({ playHeight: 2160 }, base), { height: 2160, fps: 60, bitrate: 80000 }, 'the bitrate follows what was chosen')
  for (const bad of [{ playHeight: 99 }, { playFrameRate: 61 }, { playBitrate: 1 }, { playBitrate: 999999999 }, { playBitrate: '5000' }, { playHeight: null }]) {
    assert.deepEqual(choose(bad, base), base, JSON.stringify(bad))
  }
})

test('a choice is kept with the module as the person\'s own settings', () => {
  assert.deepEqual(toSettings({ height: 720, fps: 30, bitrate: 7000 }), { playHeight: 720, playFrameRate: 30, playBitrate: 7000 })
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
