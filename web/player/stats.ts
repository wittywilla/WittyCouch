// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What the connection is doing, in numbers a person can read, from RTCPeerConnection.getStats():
// the size and rate of the picture, the bitrate that arrives, the round trip, the share of packets
// lost and of frames that were late (dropped by the decoder). The counters in a report only grow, so
// each sample is the difference from the one before.

/** One second (or so) of the stream. */
export type Sample = {
  width: number
  height: number
  /** Frames decoded a second. */
  fps: number
  /** What arrived, in kbps. */
  kbps: number
  /** The round trip to the server in milliseconds, when the browser knows it. */
  rttMs: number | null
  /** Packets lost, as a share of those that should have come, in percent. */
  lossPct: number
  /** Frames the decoder dropped for coming too late, in percent of those that came. */
  lateFramesPct: number
}

/** The running totals of a report, kept to be subtracted from the next. */
export type Counters = { at: number; bytes: number; received: number; lost: number; decoded: number; dropped: number }

type Entry = Record<string, unknown>
const num = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : 0)

/**
 * The next sample, from a report, and the counters to keep for the one after. The first report has
 * nothing to be subtracted from, so it gives no sample.
 */
export function readStats(report: { forEach(cb: (v: Entry) => void): void }, prev: Counters | null, now: number): { sample: Sample | null; counters: Counters } {
  let video: Entry | null = null
  let pair: Entry | null = null
  report.forEach((v) => {
    if (v.type === 'inbound-rtp' && (v.kind === 'video' || v.mediaType === 'video')) video = v
    else if (v.type === 'candidate-pair' && (v.nominated === true || v.state === 'succeeded') && (!pair || v.nominated === true)) pair = v
  })
  const v = video as Entry | null
  const c: Counters = {
    at: now,
    bytes: num(v?.bytesReceived),
    received: num(v?.packetsReceived),
    lost: Math.max(0, num(v?.packetsLost)),
    decoded: num(v?.framesDecoded),
    dropped: num(v?.framesDropped),
  }
  if (!v || !prev || now <= prev.at) return { sample: null, counters: c }
  const secs = (now - prev.at) / 1000
  const got = Math.max(0, c.received - prev.received)
  const lost = Math.max(0, c.lost - prev.lost)
  const frames = Math.max(0, c.decoded - prev.decoded)
  const dropped = Math.max(0, c.dropped - prev.dropped)
  const rtt = num((pair as Entry | null)?.currentRoundTripTime)
  return {
    counters: c,
    sample: {
      width: num(v.frameWidth),
      height: num(v.frameHeight),
      fps: Math.round((frames / secs) * 10) / 10,
      kbps: Math.round(((Math.max(0, c.bytes - prev.bytes) * 8) / secs / 1000) * 10) / 10,
      rttMs: rtt > 0 ? Math.round(rtt * 1000) : null,
      lossPct: got + lost > 0 ? Math.round((lost / (got + lost)) * 1000) / 10 : 0,
      lateFramesPct: frames + dropped > 0 ? Math.round((dropped / (frames + dropped)) * 1000) / 10 : 0,
    },
  }
}

/** The numbers as one line for the overlay. */
export function describe(s: Sample): string[] {
  return [
    s.width && s.height ? `${s.width}×${s.height}` : '—',
    `${Math.round(s.fps)} fps`,
    `${(s.kbps / 1000).toFixed(1)} Mbps`,
    s.rttMs === null ? '— ms' : `${s.rttMs} ms`,
    `${s.lossPct.toFixed(1)}% lost`,
  ]
}
