// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { control, isBack, takes } from '../control.ts'

const acts = (ok = true) => {
  const done = []
  return { done, begin: () => done.push('begin'), stop: async () => { done.push('stop'); return ok }, menu: () => done.push('menu'), cancel: () => done.push('cancel') }
}

test('play starts a stream that is not running, and nothing else', () => {
  for (const [phase, handled] of [['choose', true], ['ended', true], ['starting', false], ['playing', false]]) {
    const a = acts()
    assert.equal(control('play', phase, a), handled, phase)
    assert.deepEqual(a.done, handled ? ['begin'] : [], phase)
  }
})

test('stop says it was done only when it was', async () => {
  assert.equal(await control('stop', 'playing', acts()), true)
  assert.equal(await control('stop', 'starting', acts(false)), false)
  assert.equal(control('stop', 'choose', acts()), false)
})

test('what a game on a PC cannot do is never claimed', () => {
  for (const action of ['pause', 'seek', 'skip', 'next', 'previous', 'volume', 'nonsense']) assert.equal(control(action, 'playing', acts()), false, action)
})

test('Back never leaves a running game: it opens or closes the menu', () => {
  for (const [phase, handled, done] of [['playing', true, ['menu']], ['starting', true, ['cancel']], ['choose', false, []], ['ended', false, []]]) {
    const a = acts()
    assert.equal(control('back', phase, a), handled, phase)
    assert.deepEqual(a.done, done, phase)
  }
})

test('the player says which controls it takes, and knows the keys that close', () => {
  assert.deepEqual(['choose', 'starting', 'playing', 'ended'].map(takes), [['play'], ['stop'], ['stop'], ['play']])
  assert.ok(['Escape', 'GoBack', 'BrowserBack'].every(isBack) && !isBack('Enter'))
})
