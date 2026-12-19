// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The quality that follows the connection, fed stats of every kind: it steps down when a bad stretch lasts,
// back up when a good one does, and is never above what the person chose.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { advance, GOOD_AFTER, GOOD_MAX, judge, ladder, POOR_AFTER, SETTLE, start } from '../quality.ts'
import { BITRATE, HEIGHTS } from '../prefs.ts'

const ok = { width: 1920, height: 1080, fps: 60, kbps: 20000, rttMs: 10, lossPct: 0, lateFramesPct: 0 }
const lossy = { ...ok, lossPct: 5 }
const late = { ...ok, lateFramesPct: 20 }
const meh = { ...ok, lossPct: 1 }

/** Feeds samples one after the other; says what each did. */
function feed(levels, samples, q = start(), fps = 60) {
  const changes = []
  for (const s of samples) {
    const r = advance(q, s, levels, fps)
    q = r.q
    changes.push(r.change)
  }
  return { q, changes }
}
const rep = (s, n) => Array.from({ length: n }, () => s)

test('the ladder starts at the choice, only goes down, and never below what a stream can be', () => {
  for (const [height, fps, bitrate] of [[1080, 60, 20000], [2160, 120, 150000], [720, 30, 2000], [1440, 90, 9000], [1080, 60, 2500]]) {
    const chosen = { height, fps, bitrate }
    const l = ladder(chosen)
    assert.deepEqual(l[0], chosen, 'level 0 is what the person chose')
    for (let i = 1; i < l.length; i++) {
      assert.ok(l[i].height <= l[i - 1].height && l[i].bitrate <= l[i - 1].bitrate, `${JSON.stringify(l[i])} after ${JSON.stringify(l[i - 1])}`)
      assert.ok(l[i].height < l[i - 1].height || l[i].bitrate < l[i - 1].bitrate, 'each step is a step')
    }
    for (const x of l) {
      assert.ok(x.height <= height && x.bitrate <= bitrate && x.fps === fps, JSON.stringify(x))
      assert.ok(x.bitrate >= BITRATE.min && HEIGHTS.includes(x.height), JSON.stringify(x))
    }
  }
  assert.deepEqual(ladder({ height: 720, fps: 30, bitrate: 2000 }), [{ height: 720, fps: 30, bitrate: 2000 }], 'nowhere lower to go')
  assert.deepEqual(ladder({ height: 1080, fps: 60, bitrate: 20000 }).map((l) => [l.height, l.bitrate]), [[1080, 20000], [1080, 14000], [1080, 10000], [1080, 7000], [720, 7000]])
})

test('samples are told apart: lost packets, late frames or too few frames are poor, a clean one is good', () => {
  assert.equal(judge(ok, 60), 'good')
  assert.equal(judge(lossy, 60), 'poor')
  assert.equal(judge(late, 60), 'poor')
  assert.equal(judge({ ...ok, fps: 20 }, 60), 'poor')
  assert.equal(judge({ ...ok, fps: 0 }, 60), 'good', 'no frame rate yet is not slow')
  assert.equal(judge(meh, 60), 'fine')
})

test('a poor stretch that lasts steps down once, and a blip does not', () => {
  const levels = ladder({ height: 1080, fps: 60, bitrate: 20000 })
  const settled = feed(levels, rep(ok, SETTLE)).q
  const blip = feed(levels, [...rep(lossy, POOR_AFTER - 1), ok, ...rep(lossy, POOR_AFTER - 1)], settled)
  assert.deepEqual(blip.changes.filter(Boolean), [])
  assert.equal(blip.q.level, 0)
  const lasting = feed(levels, rep(lossy, POOR_AFTER), settled)
  assert.deepEqual(lasting.changes.filter(Boolean), ['down'])
  assert.equal(lasting.q.level, 1)
  for (const bad of [late, { ...ok, fps: 20 }]) assert.equal(feed(levels, rep(bad, POOR_AFTER), settled).q.level, 1)
})

test('after a step the picture is left to settle, then a bad stretch steps down again, to the bottom and no further', () => {
  const levels = ladder({ height: 1080, fps: 60, bitrate: 20000 })
  let { q } = feed(levels, rep(ok, SETTLE))
  const trail = []
  for (let i = 0; i < 200; i++) {
    const r = advance(q, lossy, levels, 60)
    q = r.q
    if (r.change) trail.push([i, q.level])
  }
  assert.deepEqual(trail.map((t) => t[1]), [1, 2, 3, 4], 'one level at a time, down to the last')
  assert.equal(trail[1][0] - trail[0][0], POOR_AFTER + SETTLE, 'each step waits for the picture to settle, then for a bad stretch')
  assert.equal(q.level, levels.length - 1)
})

test('a steady stretch steps back up one level at a time, never above the choice', () => {
  const levels = ladder({ height: 1080, fps: 60, bitrate: 20000 })
  let q = { ...start(), level: 2, settle: 0 }
  const ups = []
  for (let i = 0; i < GOOD_AFTER * 4; i++) {
    const r = advance(q, ok, levels, 60)
    q = r.q
    if (r.change) ups.push([i, q.level])
  }
  assert.deepEqual(ups.map((u) => u[1]), [1, 0])
  assert.equal(q.level, 0)
  // At the top, a good stretch does nothing more.
  const more = feed(levels, rep(ok, 500), q)
  assert.deepEqual(more.changes.filter(Boolean), [])
  assert.equal(more.q.level, 0)
})

test('a way up that did not hold is waited for longer the next time, and "fine" samples do not count towards it', () => {
  const levels = ladder({ height: 1080, fps: 60, bitrate: 20000 })
  let q = feed(levels, rep(ok, SETTLE)).q
  const wanted = []
  for (let round = 0; round < 6; round++) {
    q = feed(levels, rep(lossy, POOR_AFTER + SETTLE), q).q // down
    wanted.push(q.upAfter)
  }
  assert.ok(wanted.every((w, i) => i === 0 || w >= wanted[i - 1]) && wanted.at(-1) === GOOD_MAX, JSON.stringify(wanted))
  // Almost-good samples never add up to a step up.
  const low = { ...start(), level: 1, settle: 0 }
  assert.equal(feed(levels, rep(meh, 1000), low).q.level, 1)
})

test('nowhere to go means nothing happens, whatever the connection does', () => {
  const levels = ladder({ height: 720, fps: 30, bitrate: 2000 })
  const r = feed(levels, [...rep(ok, 20), ...rep(lossy, 100), ...rep(ok, 100)])
  assert.deepEqual(r.changes.filter(Boolean), [])
  assert.equal(r.q.level, 0)
})
