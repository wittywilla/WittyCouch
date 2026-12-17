// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What a person last chose for a stream, and what the numbers must be. Checked by tests/prefs.test.mjs.

export type Prefs = { height: number; fps: number; bitrate: number }

/** Where the choice is kept, in the page's own storage where a view has any. */
export const PREF_KEY = 'wms.moonlight'
export const HEIGHTS = [720, 1080, 1440, 2160]
export const FPS = [30, 60, 90, 120]
export const BITRATE = { min: 2000, max: 150000, step: 1000 }

const BY_HEIGHT: Record<number, number> = { 720: 10000, 1080: 20000, 1440: 40000, 2160: 80000 }

/** A bitrate that suits a size and rate: more for more frames, less for fewer. */
export function defaultBitrate(height: number, fps: number): number {
  return Math.round((BY_HEIGHT[height] ?? 20000) * (fps > 60 ? 1.5 : fps < 60 ? 0.7 : 1))
}

type Store = Pick<Storage, 'getItem' | 'setItem'>

function storage(): Store | null {
  try {
    return globalThis.localStorage ?? null
  } catch {
    return null // a sandboxed frame has none
  }
}

/** What was chosen last time, or what suits this screen: its height up to 1080, at 60. */
export function loadPrefs(screenHeight = globalThis.screen?.height || 1080, ratio = globalThis.devicePixelRatio || 1, store: Store | null = storage()): Prefs {
  try {
    const p = JSON.parse(store?.getItem(PREF_KEY) || 'null')
    if (p && HEIGHTS.includes(p.height) && FPS.includes(p.fps) && p.bitrate >= BITRATE.min && p.bitrate <= BITRATE.max) return { height: p.height, fps: p.fps, bitrate: p.bitrate }
  } catch { /* a private window, perhaps */ }
  const tall = Math.round(screenHeight * ratio)
  const height = Math.min([...HEIGHTS].reverse().find((h) => h <= tall) || 720, 1080)
  return { height, fps: 60, bitrate: defaultBitrate(height, 60) }
}

export function savePrefs(p: Prefs, store: Store | null = storage()) {
  try {
    store?.setItem(PREF_KEY, JSON.stringify(p))
  } catch { /* it just won't be remembered */ }
}

/** The width that follows this screen's shape, on an even number as encoders need. */
export function widthFor(height: number, screenWidth: number, screenHeight: number): number {
  const aspect = Math.max(1.25, Math.min(3.6, screenWidth / screenHeight))
  return Math.round((height * aspect) / 2) * 2
}

export const END_REASONS: Record<number, string> = {
  0: 'The game was closed on the PC.',
  [-100]: 'No video arrived from the PC. A firewall on the PC or its network may be blocking it.',
  [-101]: 'The PC stopped sending video.',
  [-102]: 'The PC ended the stream straight away. Check that its screen is on and its encoder is working.',
  [-103]: "The PC can't stream what's on its screen, as it's protected.",
}
