// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { couchHost, OPS } from '../src/host.ts'
import { addressOf } from '../src/found.ts'

const bridge = (params) => {
  const calls = []
  return { calls, hello: {}, params, call: async (op, args) => { calls.push([op, args]); return op === 'couchWebrtc' ? { sdp: 'answer' } : op === 'couchStarting' ? { phase: 'waking' } : { id: 's1', title: 'Game' } }, close: async () => { calls.push(['close']) } }
}

test('the player is given the PC and the game it was opened for', async () => {
  const b = bridge({ host: '12', app: '7', title: 'Space Game' })
  const h = couchHost(b)
  assert.equal(h.title, 'Space Game')
  assert.equal((await h.start({ width: 1920, height: 1080, fps: 60, bitrate: 20000 })).id, 's1')
  assert.equal(await h.answer('s1', 'offer'), 'answer')
  await h.end('s1', false)
  await h.end('s1', true)
  assert.equal(await h.starting(), 'waking')
  await h.cancelStart()
  h.close()
  assert.deepEqual(b.calls, [
    ['couchPlay', { path: { id: '12', app: '7' }, body: { width: 1920, height: 1080, fps: 60, bitrate: 20000 } }],
    ['couchWebrtc', { path: { sid: 's1' }, body: { sdp: 'offer' } }],
    ['couchEnd', { path: { sid: 's1' } }],
    ['couchEnd', { path: { sid: 's1' }, query: { quit: 1 } }],
    ['couchStarting', undefined],
    ['couchStartCancel', undefined],
    ['close'],
  ])
  assert.deepEqual(Object.values(OPS).sort(), ['couchAddHost', 'couchEnd', 'couchFind', 'couchHosts', 'couchPlay', 'couchStartCancel', 'couchStarting', 'couchWebrtc'])
})

test('a page opened with no PC or game, or with anything else in their place, plays nothing', () => {
  for (const params of [{}, { host: '1' }, { app: '1' }, { host: 'x', app: '1' }, { host: '1/../2', app: '1' }, { host: '1', app: '7?x=1' }, { host: {}, app: 1 }]) assert.equal(couchHost(bridge(params)), null, JSON.stringify(params))
  assert.equal(couchHost(bridge({ host: 1, app: 2 })).title, 'Game', 'numbers pass, with a title of its own')
})

test('a found PC is added by the address that reaches it', () => {
  assert.equal(addressOf({ address: '10.0.0.5', port: 47989 }), '10.0.0.5')
  assert.equal(addressOf({ address: '10.0.0.5', port: 0 }), '10.0.0.5')
  assert.equal(addressOf({ address: '10.0.0.5', port: 48000 }), '10.0.0.5:48000')
})
