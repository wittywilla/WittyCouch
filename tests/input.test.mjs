// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What the page sends a PC: each message is exactly what the module's relay accepts (the sizes and
// ranges are in crates/wittycouch/src/relay/input.rs, which checks them again).
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { Pads, buttonMessage, keyMessage, moveMessage, padMessage, positionMessage, readPad, scrollMessage, TOUCH_BUTTONS, vkFor } from '../src/input.ts'

const bytes = (u) => [...u]
const none = { shiftKey: false, ctrlKey: false, altKey: false, metaKey: false }

test('a controller message is a type byte and 18 bytes', () => {
  const m = padMessage(2, 0b111, { buttons: 0x1000 | 0x0100, lt: 5, rt: 6, lx: -1, ly: 2, rx: 3, ry: -4 })
  assert.equal(m.length, 19)
  assert.equal(m[0], 65)
  assert.equal(m[1], 2)
  assert.equal(m[2], 0)
  assert.deepEqual(bytes(m.slice(3, 5)), [7, 0])
  assert.deepEqual(bytes(m.slice(5, 9)), [0x00, 0x11, 0, 0])
  assert.deepEqual([m[9], m[10]], [5, 6])
  assert.deepEqual(bytes(m.slice(11)), [0xff, 0xff, 2, 0, 3, 0, 0xfc, 0xff])
})

test('a browser pad reads as the PC\'s controller, with a dead zone and the up axis turned', () => {
  const buttons = Array.from({ length: 17 }, () => ({ pressed: false, value: 0 }))
  buttons[0].pressed = true
  buttons[7] = { pressed: true, value: 1 }
  buttons[12].pressed = true
  const s = readPad({ buttons, axes: [0.05, -1, 1, 0.5] })
  assert.equal(s.buttons, 0x1000 | 0x0001)
  assert.deepEqual([s.lt, s.rt, s.lx, s.ly, s.rx, s.ry], [0, 255, 0, 32767, 32767, -16383])
})

test('keys are told by the physical key, as the PC numbers them', () => {
  assert.equal(vkFor('KeyA'), 65)
  assert.equal(vkFor('Digit0'), 48)
  assert.equal(vkFor('F5'), 0x74)
  assert.equal(vkFor('Escape'), 0x1b)
  assert.equal(vkFor('Unknown'), undefined)
  assert.deepEqual(bytes(keyMessage('KeyA', true, none)), [68, 65, 0x80, 3, 0])
  assert.deepEqual(bytes(keyMessage('KeyA', false, { ...none, shiftKey: true, ctrlKey: true })), [68, 65, 0x80, 4, 3])
  assert.equal(keyMessage('ArrowLeft', true, none)[4], 0x10, 'the extended flag')
  assert.equal(keyMessage('Nope', true, none), null)
})

test('the mouse', () => {
  assert.deepEqual(bytes(moveMessage(-2, 300)), [66, 0xfe, 0xff, 0x2c, 0x01])
  assert.deepEqual(bytes(moveMessage(99999, -99999)), [66, 0xff, 0x7f, 0x00, 0x80], 'kept to 16 bits')
  assert.deepEqual(bytes(buttonMessage(0, true)), [67, 7, 1])
  assert.deepEqual(bytes(buttonMessage(2, false)), [67, 8, 3])
  assert.deepEqual(bytes(buttonMessage(4, true)), [67, 7, 5])
  assert.deepEqual(bytes(positionMessage(10, 20, 1920, 1080)), [72, 10, 0, 20, 0, 0x80, 0x07, 0x38, 0x04])
  assert.deepEqual(bytes(scrollMessage(-120, false)), [69, 0x88, 0xff])
  assert.deepEqual(bytes(scrollMessage(5, true)), [74, 5, 0])
})

test('the on-screen buttons are the ones a pad has', () => {
  assert.equal(TOUCH_BUTTONS.a, 0x1000)
  assert.equal(TOUCH_BUTTONS.start, 0x0010)
  assert.equal(new Set(Object.values(TOUCH_BUTTONS)).size, Object.keys(TOUCH_BUTTONS).length)
})

// The game menu (COU-032): holding Start, Back and both shoulders opens it, and while it is open the game
// hears nothing and starts from nothing held down. The controller list and the clock are stand-ins.
function withPads(run) {
  const keep = ['navigator', 'document', 'performance'].map((k) => [k, Object.getOwnPropertyDescriptor(globalThis, k)])
  let now = 1000
  let list = []
  const set = (k, value) => Object.defineProperty(globalThis, k, { value, configurable: true, writable: true })
  set('navigator', { getGamepads: () => list })
  set('document', { hidden: false })
  set('performance', { now: () => now })
  try {
    return run({ at: (t) => { now = t }, held: (...i) => { list = i.length ? [{ connected: true, buttons: heldButtons(i), axes: [0, 0, 0, 0] }] : [] } })
  } finally {
    for (const [k, d] of keep) d ? Object.defineProperty(globalThis, k, d) : delete globalThis[k]
  }
}
// Standard mapping: 8 Back, 9 Start, 4 and 5 the shoulders.
const heldButtons = (down) => Array.from({ length: 17 }, (_, n) => ({ pressed: down.includes(n), value: down.includes(n) ? 1 : 0 }))

test('the game menu opens after the pad combination is held, not before', () => {
  withPads(({ at, held }) => {
    let opened = 0
    const sent = []
    const pads = new Pads((m, reliable) => sent.push([m, reliable]), () => { opened++ }, () => {})
    held(4, 5, 8, 9)
    at(1000); pads.poll()
    at(1500); pads.poll()
    assert.equal(opened, 0, 'half a second is not enough')
    at(1900); pads.poll()
    assert.equal(opened, 1, 'held for most of a second')
    // Let go and press again: the count starts over.
    held(4); at(2000); pads.poll()
    held(4, 5, 8, 9); at(2100); pads.poll(); at(2300); pads.poll()
    assert.equal(opened, 1)
  })
})

test('while the menu is open the game is sent nothing, and starts from nothing held', () => {
  withPads(({ at, held }) => {
    const sent = []
    const pads = new Pads((m) => sent.push(m), () => {}, () => {})
    held(0)
    at(1000); pads.poll()
    assert.equal(pads.connected, 1)
    const before = sent.length
    pads.setPaused(true)
    assert.equal(sent.length, before + 1, 'one message that lets go of everything')
    assert.deepEqual(bytes(sent.at(-1).slice(5, 9)), [0, 0, 0, 0])
    at(1300); pads.poll()
    assert.equal(sent.length, before + 1, 'nothing while paused')
    pads.setPaused(false)
    at(1400); pads.poll()
    assert.equal(sent.length, before + 2, 'sending again afterwards')
  })
})
