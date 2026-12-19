// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The view "play" (views.play in witty.json): one game of one of the person's PCs, streamed into the page
// by the player WittyCouch and WittyRigs share (web/player). It holds no token and asks only this module's
// own routes through the view bridge.
import { mountPlayer } from '../web/player/index.ts'
import { couchHost } from './host.ts'

void mountPlayer(couchHost, 'This page needs a PC and a game to play.')
