// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What adding a PC answers, and the ways to play the page tells of.

export type Added = { id: number; name: string }

/** How each kind of device plays, and what it needs. */
export const WAYS_TO_PLAY: { who: string; how: string }[] = [
  { who: 'A browser on a computer or a phone', how: 'Press a game and it plays in the page, with a keyboard, a mouse, a controller or the on-screen buttons.' },
  { who: 'The desktop and Android apps', how: 'Play in the app itself, or open the game in Moonlight if you have it paired with the PC too.' },
  { who: 'A TV or a box', how: 'Open Moonlight on the TV: the PC appears there once it is paired with Moonlight as well.' },
]

