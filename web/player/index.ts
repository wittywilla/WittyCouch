// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The player and session code WittyCouch and WittyRigs share (package export "./player"): the page
// that streams a game PC into the browser, with its input, its reconnecting, its connection stats
// and its automatic quality. Each module gives it a PlayerHost for its own routes (host.ts).
export { default as Player } from './Player.tsx'
export { applyTheme, playerHost, text, type Bridge, type PlayerHost, type PlayerOps, type StartPhase, type StreamInfo, type StreamRequest } from './host.ts'
export { mountPlayer } from './mount.tsx'
