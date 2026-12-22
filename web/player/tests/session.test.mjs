// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What the player does when its connection drops: the reconnect state machine, on a clock of its own.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { BACKOFF, GONE, GRACE, LOST, Reconnector } from '../session.ts'

/** A clock that only moves when told to, and runs what falls due in order. */
function clock() {
  let now = 0
  let next = 1
  const waiting = new Map()
  return {
    after: (ms, fn) => { const id = next++; waiting.set(id, { at: now + ms, fn }); return id },
    clear: (id) => waiting.delete(id),
    pending: () => waiting.size,
    /** Moves on by `ms`, letting each promise settle before the next timer. */
    async advance(ms) {
      const end = now + ms
      for (;;) {
        const due = [...waiting].filter(([, t]) => t.at <= end).sort((a, b) => a[1].at - b[1].at)[0]
        if (!due) break
        waiting.delete(due[0])
        now = due[1].at
        due[1].fn()
        for (let i = 0; i < 10; i++) await Promise.resolve()
      }
      now = end
    },
  }
}

function rig({ joins = [] } = {}) {
  const c = clock()
  const links = []
  const tried = []
  const r = new Reconnector(
    async () => { tried.push(tried.length + 1); const next = joins[tried.length - 1]; if (next instanceof Error) throw next },
    (e) => (e.gone ? 'gone' : 'again'),
    (l) => links.push(l),
    c,
  )
  return { r, c, links, tried, states: () => links.map((l) => l.state) }
}

test('a drop is joined again after the first wait, and "live" says so once the media is back', async () => {
  const { r, c, links, tried } = rig()
  r.connected()
  assert.deepEqual(links, [{ state: 'live' }])
  r.failed()
  assert.deepEqual(links.at(-1), { state: 'reconnecting', attempt: 1, of: BACKOFF.length, wait: BACKOFF[0] })
  assert.equal(tried.length, 0, 'not before the wait')
  await c.advance(BACKOFF[0])
  assert.equal(tried.length, 1)
  r.connected()
  assert.deepEqual(links.at(-1), { state: 'live' })
  assert.equal(c.pending(), 0, 'nothing is left waiting once it is back')
})

test('each failed try waits longer, and after the last the person is told, with nothing left running', async () => {
  const boom = new Error('no answer')
  const { r, c, links, tried } = rig({ joins: BACKOFF.map(() => boom) })
  r.connected()
  r.failed()
  const seen = []
  for (const wait of BACKOFF) {
    seen.push(r.link)
    await c.advance(wait)
  }
  assert.deepEqual(seen.map((l) => [l.attempt, l.wait]), BACKOFF.map((w, i) => [i + 1, w]))
  assert.equal(tried.length, BACKOFF.length)
  assert.deepEqual(links.at(-1), { state: 'lost', message: LOST })
  assert.equal(c.pending(), 0)
  await c.advance(10 * 60_000)
  assert.equal(tried.length, BACKOFF.length, 'it gave up, and stays given up')
})

test('a stream that is gone for good is not tried again', async () => {
  const gone = Object.assign(new Error('That stream has ended.'), { gone: true })
  const { r, c, links, tried } = rig({ joins: [gone] })
  r.connected()
  r.failed()
  await c.advance(BACKOFF[0])
  assert.equal(tried.length, 1)
  assert.deepEqual(links.at(-1), { state: 'lost', message: GONE })
  assert.equal(c.pending(), 0)
})

test('"disconnected" is given a moment to come back by itself, and then is treated as a drop', async () => {
  const a = rig()
  a.r.connected()
  a.r.disconnected()
  await a.c.advance(GRACE - 1)
  a.r.connected()
  await a.c.advance(60_000)
  assert.deepEqual(a.states(), ['live'], 'it came back: no reconnecting was shown')
  assert.equal(a.tried.length, 0)
  const b = rig()
  b.r.connected()
  b.r.disconnected()
  b.r.disconnected()
  await b.c.advance(GRACE)
  assert.equal(b.r.link.state, 'reconnecting')
  await b.c.advance(BACKOFF[0])
  assert.equal(b.tried.length, 1)
})

test('a try that is answered but never carries media is counted as failed, and the next one follows', async () => {
  const { r, c, links, tried } = rig()
  r.connected()
  r.failed()
  await c.advance(BACKOFF[0])
  assert.equal(tried.length, 1)
  await c.advance(BACKOFF[1] + GRACE)
  assert.equal(links.at(-1).attempt, 2, 'the second try was announced')
  await c.advance(BACKOFF[1])
  assert.equal(tried.length, 2)
})

test('a second failure while one is being dealt with changes nothing, and stopping ends everything', async () => {
  const { r, c, links, tried } = rig()
  r.connected()
  r.failed()
  r.failed()
  assert.equal(links.filter((l) => l.state === 'reconnecting').length, 1)
  r.stop()
  await c.advance(60_000)
  assert.equal(tried.length, 0)
  assert.equal(c.pending(), 0)
  r.failed()
  r.connected()
  assert.equal(links.at(-1).state, 'reconnecting', 'a stopped one says nothing more')
})
