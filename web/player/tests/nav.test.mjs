// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { nextIndex, padSteps } from '../nav.ts'

const pad = (pressed = [], axes = [0, 0]) => ({ buttons: Array.from({ length: 17 }, (_, i) => ({ pressed: pressed.includes(i) })), axes })

test('any controller moves through a panel, by its buttons or its stick', () => {
  assert.deepEqual([...padSteps([null, pad([12, 0])])], ['up', 'press'])
  assert.deepEqual([...padSteps([pad([1], [0, 0.9])])], ['back', 'down'])
  assert.deepEqual([...padSteps([pad([], [-0.9, 0.3])])], ['left'])
  assert.equal(padSteps([pad([], [0.2, -0.2])]).size, 0)
})

test('focus goes round the panel', () => {
  assert.equal(nextIndex(-1, 3, -1), 0)
  assert.equal(nextIndex(0, 3, -1), 2)
  assert.equal(nextIndex(2, 3, 1), 0)
})
