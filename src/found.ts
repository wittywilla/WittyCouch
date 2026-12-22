// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What the page adds a found PC by, and the ways to play it tells of.

export type Found = { name: string; address: string; port: number; added: boolean }
export type Added = { id: number; name: string }

/** The usual port of a PC, which an address leaves out. */
const USUAL = 47989

/** The address a found PC is added by. */
export const addressOf = (f: Pick<Found, 'address' | 'port'>) => (f.port && f.port !== USUAL ? `${f.address}:${f.port}` : f.address)

/** How each kind of device plays, and what it needs. */
export const WAYS_TO_PLAY: { who: string; how: string }[] = [
  { who: 'A browser on a computer or a phone', how: 'Press a game and it plays in the page, with a keyboard, a mouse, a controller or the on-screen buttons.' },
  { who: 'The desktop and Android apps', how: 'Play in the app itself, or open the game in Moonlight if you have it paired with the PC too.' },
  { who: 'A TV or a box', how: 'Open Moonlight on the TV: the PC appears there once it is paired with Moonlight as well.' },
]

