// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The numbers behind the overlay: what a getStats() report says, as differences between two reports.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { describe, readStats } from '../stats.ts'

const report = (entries) => ({ forEach: (cb) => entries.forEach(cb) })
const video = (o) => ({ type: 'inbound-rtp', kind: 'video', frameWidth: 1920, frameHeight: 1080, bytesReceived: 0, packetsReceived: 0, packetsLost: 0, framesDecoded: 0, framesDropped: 0, ...o })

test('the first report has nothing to be compared with, and the next gives a second\'s numbers', () => {
  const first = readStats(report([video({ bytesReceived: 1_000_000, packetsReceived: 1000, framesDecoded: 600 })]), null, 10_000)
  assert.equal(first.sample, null)
  const next = readStats(report([
    video({ bytesReceived: 1_000_000 + 2_500_000, packetsReceived: 1000 + 2000, packetsLost: 20, framesDecoded: 600 + 60, framesDropped: 3 }),
    { type: 'candidate-pair', nominated: true, currentRoundTripTime: 0.0124 },
  ]), first.counters, 11_000)
  assert.deepEqual(next.sample, { width: 1920, height: 1080, fps: 60, kbps: 20000, rttMs: 12, lossPct: 1, lateFramesPct: 4.8 })
  assert.deepEqual(describe(next.sample), ['1920×1080', '60 fps', '20.0 Mbps', '12 ms', '1.0% lost'])
})

test('a longer or shorter gap between reports is the rate over that gap', () => {
  const a = readStats(report([video({ bytesReceived: 0, framesDecoded: 0 })]), null, 0).counters
  const s = readStats(report([video({ bytesReceived: 1_250_000, framesDecoded: 120 })]), a, 2000).sample
  assert.deepEqual([s.kbps, s.fps], [5000, 60])
})

test('what a browser leaves out is left out, not made up', () => {
  const a = readStats(report([]), null, 0)
  assert.equal(a.sample, null)
  assert.equal(readStats(report([]), a.counters, 1000).sample, null, 'no video yet')
  const c = readStats(report([video({})]), null, 0).counters
  const s = readStats(report([video({ frameWidth: undefined, frameHeight: undefined }), { type: 'candidate-pair', state: 'succeeded' }]), c, 1000).sample
  assert.deepEqual([s.width, s.height, s.rttMs, s.lossPct, s.lateFramesPct, s.fps, s.kbps], [0, 0, null, 0, 0, 0, 0])
  assert.equal(describe(s)[0], '—')
})

test('counters that go backwards (a stream that restarted) never give negative numbers', () => {
  const before = readStats(report([video({ bytesReceived: 9_000_000, packetsReceived: 9000, packetsLost: 50, framesDecoded: 5000, framesDropped: 40 })]), null, 0).counters
  const s = readStats(report([video({ bytesReceived: 100, packetsReceived: 1, packetsLost: 0, framesDecoded: 1 })]), before, 1000).sample
  for (const v of [s.kbps, s.fps, s.lossPct, s.lateFramesPct]) assert.ok(v >= 0, JSON.stringify(s))
})
