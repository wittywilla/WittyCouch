// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What the app's own controls (a remote, a headset, the lock screen) do to the player, through the view
// bridge's `control`. A handler answers true only when the thing was done. A game on a PC can't be paused
// or sought from here, so only `play` and `stop` mean anything. Checked by tests/control.test.mjs.

export type Phase = 'choose' | 'starting' | 'playing' | 'ended'
export type Handler = (action: string) => boolean | Promise<boolean>
/** Where the player on the page leaves its handler; empty while there is no player. */
export type Asked = {
  current: Handler | null
  /** Says which of the app's controls the player takes now. */
  controls?(actions: ('play' | 'stop')[]): void
  /** The app's Back: whether the player used it. */
  back?: (() => boolean) | null
}
export type Acts = {
  /** Starts the stream. */
  begin(): void
  /** Ends the stream or the start on its way, and closes the view: whether it did. */
  stop(): Promise<boolean>
}

/** The controls that mean something in a phase. */
export const takes = (phase: Phase): ('play' | 'stop')[] => (phase === 'choose' || phase === 'ended' ? ['play'] : ['stop'])

/** The keys that close what is open: Escape, and a remote's Back. */
export const isBack = (key: string) => key === 'Escape' || key === 'GoBack' || key === 'BrowserBack'

export function control(action: string, phase: Phase, acts: Acts): boolean | Promise<boolean> {
  if (action === 'play' && (phase === 'choose' || phase === 'ended')) {
    acts.begin()
    return true
  }
  if (action === 'stop' && (phase === 'starting' || phase === 'playing')) return acts.stop()
  return false
}
