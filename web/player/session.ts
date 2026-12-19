// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What the player does when its connection drops: tries to join the same stream again (the game
// keeps running on the PC), a few times with growing waits, in view of the person, and then gives
// up with a clear message. The machine knows nothing of WebRTC: the player gives it a way to try
// and tells it how the connection is, so every step can be tested with a clock of its own.

/** Waits before each try to join again, in milliseconds. */
export const BACKOFF = [500, 1000, 2000, 4000, 8000] as const
/** How long a connection that says it is "disconnected" is given to come back by itself. */
export const GRACE = 3000
/** The longest a game is waited for on its way, a PC waking included, before the page gives up. */
export const START_LIMIT = 150_000

export type Link =
  | { state: 'idle' }
  | { state: 'live' }
  /** `attempt` of `of`, the next one in `wait` milliseconds. */
  | { state: 'reconnecting'; attempt: number; of: number; wait: number }
  | { state: 'lost'; message: string }

/** What a failed try says about the stream: it is gone for good, or may still be there. */
export type Verdict = 'again' | 'gone'

export type Timers = {
  after: (ms: number, fn: () => void) => unknown
  clear: (handle: unknown) => void
}
const real: Timers = { after: (ms, fn) => setTimeout(fn, ms), clear: (h) => clearTimeout(h as ReturnType<typeof setTimeout>) }

export const LOST = 'The connection to the PC was lost, and it couldn\'t be joined again.'
export const GONE = 'The stream has ended.'

export class Reconnector {
  link: Link = { state: 'idle' }
  private timer: unknown = null
  private running = false
  private stopped = false
  // Plain fields, not constructor parameters: the tests run this file as it is, with its types stripped.
  private join: () => Promise<void>
  private judge: (e: unknown) => Verdict
  private onLink: (l: Link) => void
  private timers: Timers
  private delays: readonly number[]
  private grace: number
  /**
   * `join` joins the stream again: it resolves when the browser has been given an answer, and
   * rejects when it can't, and `judge` says whether that means the stream is gone for good.
   */
  constructor(join: () => Promise<void>, judge: (e: unknown) => Verdict, onLink: (l: Link) => void, timers: Timers = real, delays: readonly number[] = BACKOFF, grace = GRACE) {
    this.join = join
    this.judge = judge
    this.onLink = onLink
    this.timers = timers
    this.delays = delays
    this.grace = grace
  }

  private set(l: Link) {
    this.link = l
    this.onLink(l)
  }
  private cancelTimer() {
    if (this.timer !== null) this.timers.clear(this.timer)
    this.timer = null
  }

  /** The connection is up. */
  connected() {
    if (this.stopped) return
    this.cancelTimer()
    this.running = false
    if (this.link.state !== 'live') this.set({ state: 'live' })
  }

  /** The connection says "disconnected": it often comes back by itself, so it is given a moment. */
  disconnected() {
    if (this.stopped || this.running || this.timer !== null) return
    this.timer = this.timers.after(this.grace, () => { this.timer = null; this.failed() })
  }

  /** The connection failed, or didn't come back: join the stream again. */
  failed() {
    if (this.stopped || this.running) return
    this.cancelTimer()
    this.running = true
    this.next(1)
  }

  private next(attempt: number) {
    if (this.stopped) return
    const of = this.delays.length
    const wait = this.delays[attempt - 1]
    this.set({ state: 'reconnecting', attempt, of, wait })
    this.timer = this.timers.after(wait, async () => {
      this.timer = null
      try {
        await this.join()
        // The answer is in. `connected()` says when the media is, and a try that doesn't get there fails again.
        this.timer = this.timers.after(this.delays[Math.min(attempt, of - 1)] + this.grace, () => { this.timer = null; this.retry(attempt) })
      } catch (e) {
        if (this.stopped) return
        if (this.judge(e) === 'gone') return this.giveUp(GONE)
        this.retry(attempt)
      }
    })
  }

  private retry(attempt: number) {
    if (this.stopped || !this.running) return
    if (attempt >= this.delays.length) return this.giveUp(LOST)
    this.next(attempt + 1)
  }

  private giveUp(message: string) {
    this.cancelTimer()
    this.running = false
    this.set({ state: 'lost', message })
  }

  /** The person left, or the stream was ended on purpose. */
  stop() {
    this.stopped = true
    this.cancelTimer()
  }
}
