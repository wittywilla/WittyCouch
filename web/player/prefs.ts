// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What a person may choose for a stream, and what the numbers must be. Their choice is kept by the module, as
// settings of their own (playHeight, playFrameRate, playBitrate in settings.json), never by the page. Checked by tests/prefs.test.mjs.

export type Prefs = { height: number; fps: number; bitrate: number }

export const HEIGHTS = [720, 1080, 1440, 2160]
export const FPS = [30, 60, 90, 120]
export const BITRATE = { min: 2000, max: 150000, step: 1000 }

const BY_HEIGHT: Record<number, number> = { 720: 10000, 1080: 20000, 1440: 40000, 2160: 80000 }

/** A bitrate that suits a size and rate: more for more frames, less for fewer. */
export function defaultBitrate(height: number, fps: number): number {
  return Math.round((BY_HEIGHT[height] ?? 20000) * (fps > 60 ? 1.5 : fps < 60 ? 0.7 : 1))
}

/** What suits this screen: its height up to 1080, at 60. */
export function suitedPrefs(screenHeight = globalThis.screen?.height || 1080, ratio = globalThis.devicePixelRatio || 1): Prefs {
  const tall = Math.round(screenHeight * ratio)
  const height = Math.min([...HEIGHTS].reverse().find((h) => h <= tall) || 720, 1080)
  return { height, fps: 60, bitrate: defaultBitrate(height, 60) }
}

/**
 * What the person chose, from the module's answer (`witty.settings.get`), over what suits this screen.
 * A value outside what the page offers, or not there, is not a choice.
 */
export function choose(values: Record<string, unknown> | undefined, base: Prefs = suitedPrefs()): Prefs {
  const v = values ?? {}
  const height = HEIGHTS.includes(v.playHeight as number) ? (v.playHeight as number) : base.height
  const fps = FPS.includes(v.playFrameRate as number) ? (v.playFrameRate as number) : base.fps
  const b = v.playBitrate
  const bitrate = typeof b === 'number' && Number.isInteger(b) && b >= BITRATE.min && b <= BITRATE.max ? b : defaultBitrate(height, fps)
  return { height, fps, bitrate }
}

/** What to keep with the module for a choice: its settings, by their keys. */
export const toSettings = (p: Prefs) => ({ playHeight: p.height, playFrameRate: p.fps, playBitrate: p.bitrate })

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
