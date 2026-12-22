// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { dirOf } from '../host.ts'

test('the page reads the way the person’s language does', () => {
  for (const l of ['ar', 'ar-EG', 'he', 'fa_IR', 'UR']) assert.equal(dirOf(l), 'rtl', l)
  for (const l of ['en', 'de-DE', 'ja', '', undefined, 7]) assert.equal(dirOf(l), 'ltr', String(l))
})
