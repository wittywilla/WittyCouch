// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// How the pages reach the module: only through the view bridge, by the operations api.json names,
// as the person looking. Nothing here holds a token or makes a request of its own. The player's
// own side of this (what it asks of its host) is the shared player's (web/player/host.ts).
import { playerHost, text, type Bridge, type PlayerHost } from '../web/player/host.ts'

export { applyTheme, type Bridge } from '../web/player/host.ts'

/** The operations of api.json the pages call. */
export const OPS = {
  hosts: 'couchHosts',
  add: 'couchAddHost',
  find: 'couchFind',
  play: 'couchPlay',
  starting: 'couchStarting',
  cancelStart: 'couchStartCancel',
  webrtc: 'couchWebrtc',
  end: 'couchEnd',
} as const

/** The player's host: which game of which PC the page was opened for, from the view's parameters. */
export function couchHost(b: Bridge): PlayerHost | null {
  const host = text(b.params.host, 20)
  const app = text(b.params.app, 20)
  if (!/^\d+$/.test(host) || !/^\d+$/.test(app)) return null
  const ops = { start: OPS.play, startPath: { id: host, app }, starting: OPS.starting, cancelStart: OPS.cancelStart, webrtc: OPS.webrtc, end: OPS.end }
  return playerHost(b, ops, text(b.params.title, 200))
}
