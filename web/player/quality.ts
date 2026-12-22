// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Quality that follows the connection. The person's own choice (size, rate, bitrate) is the best
// there is: when packets keep getting lost or frames keep arriving late, the bitrate steps down,
// and the size when the bitrate has gone as low as it usefully goes. When it has been steady for a
// while it steps back up, one step at a time, and never above the choice. A step is a restart of
// the stream at the new numbers (the game keeps running), so steps are rare: a bad stretch has to
// last, a good one has to last longer, and going up is waited for longer each time it didn't hold.
import { BITRATE, HEIGHTS, defaultBitrate } from './prefs.ts'
import type { Sample } from './stats.ts'

export type Level = { height: number; fps: number; bitrate: number }

/** Samples (about a second each) in a row that are poor before the quality steps down. */
export const POOR_AFTER = 6
/** Samples in a row that are good before it steps back up, the first time. */
export const GOOD_AFTER = 30
/** The most that is waited before stepping up, after steps up that didn't hold. */
export const GOOD_MAX = 240
/** Samples left alone after a restart, while the picture settles. */
export const SETTLE = 8
/** Packets lost, in percent, that make a sample poor. */
export const POOR_LOSS = 2
/** Late frames, in percent, that make a sample poor. */
export const POOR_LATE = 8
/** Below this share of the wanted frame rate a sample is poor. */
export const POOR_FPS = 0.6

const FRACTIONS = [1, 0.7, 0.5, 0.35]
const round = (kbps: number) => Math.max(BITRATE.min, Math.round(kbps / 1000) * 1000)

/**
 * The levels from the person's choice (first) downwards: lower bitrates at the chosen size, then
 * smaller sizes. Nothing is above the choice and each step is less than the one before.
 */
export function ladder(chosen: Level): Level[] {
  const out: Level[] = []
  const push = (l: Level) => {
    const last = out[out.length - 1]
    if (!last || l.height < last.height || l.bitrate < last.bitrate) out.push(l)
  }
  for (const f of FRACTIONS) push({ ...chosen, bitrate: f === 1 ? chosen.bitrate : Math.min(chosen.bitrate, round(chosen.bitrate * f)) })
  let rate = out[out.length - 1].bitrate
  for (const h of [...HEIGHTS].reverse().filter((h) => h < chosen.height)) {
    rate = Math.min(rate, Math.max(BITRATE.min, defaultBitrate(h, chosen.fps)))
    push({ height: h, fps: chosen.fps, bitrate: rate })
  }
  return out
}

/** How one sample was: bad enough to count against the stream, plainly fine, or neither. */
export function judge(s: Sample, fps: number): 'poor' | 'good' | 'fine' {
  const slow = s.fps > 0 && s.fps < fps * POOR_FPS
  if (s.lossPct >= POOR_LOSS || s.lateFramesPct >= POOR_LATE || slow) return 'poor'
  return s.lossPct < 0.5 && s.lateFramesPct < 1 ? 'good' : 'fine'
}

export type Quality = {
  /** Index into the ladder: 0 is what the person chose. */
  level: number
  poor: number
  good: number
  settle: number
  /** Good samples wanted before the next step up. */
  upAfter: number
}

export const start = (): Quality => ({ level: 0, poor: 0, good: 0, settle: SETTLE, upAfter: GOOD_AFTER })

/** What a sample does to the quality, and whether the stream is to be restarted at another level. */
export function advance(q: Quality, s: Sample, levels: readonly Level[], fps: number): { q: Quality; change: 'down' | 'up' | null } {
  if (q.settle > 0) return { q: { ...q, settle: q.settle - 1 }, change: null }
  const j = judge(s, fps)
  if (j === 'poor') {
    const poor = q.poor + 1
    if (poor >= POOR_AFTER && q.level < levels.length - 1) {
      // A way up that didn't hold is waited for longer next time.
      return { q: { level: q.level + 1, poor: 0, good: 0, settle: SETTLE, upAfter: Math.min(GOOD_MAX, q.upAfter * 2) }, change: 'down' }
    }
    return { q: { ...q, poor, good: 0 }, change: null }
  }
  const good = j === 'good' ? q.good + 1 : q.good
  if (q.level > 0 && good >= q.upAfter) return { q: { ...q, level: q.level - 1, poor: 0, good: 0, settle: SETTLE }, change: 'up' }
  return { q: { ...q, poor: 0, good }, change: null }
}
