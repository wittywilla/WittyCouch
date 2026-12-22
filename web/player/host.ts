// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// How the player reaches its module: only through the view bridge, by the operations the module's
// api.json names, as the person looking. Nothing here holds a token or makes a request of its own.
// WittyCouch and WittyRigs both play through this; each names its own operations.

export type StreamRequest = { width: number; height: number; fps: number; bitrate: number }
export type StreamInfo = { id: string; title: string; width?: number; height?: number; fps?: number }
/** What a game on its way is waiting for. */
export type StartPhase = 'waking' | 'starting' | null

/** What the player needs of its page. */
export interface PlayerHost {
  title: string
  start(req: StreamRequest): Promise<StreamInfo>
  /** What the start in progress is waiting for: the PC waking, or the game starting. */
  starting(): Promise<StartPhase>
  /** Gives up the start in progress (a PC that is still waking). */
  cancelStart(): Promise<void>
  answer(sid: string, sdp: string): Promise<string>
  end(sid: string, quit: boolean): Promise<void>
  /** The person's own play settings, as the module has them (nothing set is left out). */
  settings(): Promise<Record<string, unknown>>
  /** Keeps the person's play settings with the module. */
  keep(values: Record<string, number>): Promise<void>
  close(): void
}

/** The parts of the bridge (sdk/ts/bridge.js) the pages use. */
export type Bridge = {
  hello: { person?: { admin?: boolean }; theme?: unknown; locale?: unknown; device?: unknown }
  params: Record<string, unknown>
  call: (operation: string, args?: { path?: Record<string, string | number>; query?: Record<string, string | number | boolean>; body?: unknown }) => Promise<unknown>
  close: (result?: unknown) => Promise<unknown>
  settings: {
    get: () => Promise<{ values: Record<string, unknown> }>
    save: (values: Record<string, unknown>) => Promise<{ values: Record<string, unknown> }>
  }
}

/** The operations of a module's api.json the player calls, and where the game to play is. */
export type PlayerOps = {
  /** Starts the stream: POST, its body a StreamRequest. */
  start: string
  /** Where it is called: the path parameters that name the game. */
  startPath: Record<string, string>
  starting: string
  cancelStart: string
  webrtc: string
  end: string
}

/** A value from the view's parameters, as text of at most `max` characters. */
export const text = (v: unknown, max: number) => (typeof v === 'string' ? v : typeof v === 'number' ? String(v) : '').slice(0, max)

/** The player's host for one game, through the bridge. */
export function playerHost(b: Bridge, ops: PlayerOps, title: string): PlayerHost {
  return {
    title: title || 'Game',
    start: (req) => b.call(ops.start, { path: ops.startPath, body: req }) as Promise<StreamInfo>,
    starting: async () => {
      const p = ((await b.call(ops.starting)) as { phase?: unknown } | null)?.phase
      return p === 'waking' || p === 'starting' ? p : null
    },
    cancelStart: async () => void (await b.call(ops.cancelStart)),
    answer: async (sid, sdp) => ((await b.call(ops.webrtc, { path: { sid }, body: { sdp } })) as { sdp: string }).sdp,
    end: async (sid, quit) => {
      await b.call(ops.end, { path: { sid }, ...(quit ? { query: { quit: 1 } } : {}) })
    },
    settings: async () => (await b.settings.get()).values ?? {},
    keep: async (values) => void (await b.settings.save(values)),
    close: () => void b.close().catch(() => {}),
  }
}

/** Puts the host's look on the page: the mode, and every token it gives as a custom property. */
export function applyTheme(theme: unknown) {
  const t = theme as { mode?: string; tokens?: Record<string, string | number> } | null
  const root = document.documentElement
  if (t?.mode === 'light' || t?.mode === 'dark') root.dataset.mode = t.mode
  for (const [k, v] of Object.entries(t?.tokens ?? {})) {
    if (/^(--)?[a-z0-9-]{1,40}$/.test(k)) root.style.setProperty(k.startsWith('--') ? k : '--' + k, String(v))
  }
}

/** The languages written right to left, by their first subtag. */
const RTL = ['ar', 'arc', 'ckb', 'dv', 'fa', 'he', 'ks', 'ku', 'nqo', 'ps', 'sd', 'syr', 'ug', 'ur', 'yi']

/** Which way the page reads in a language such as `ar-EG`; left to right when none is said. */
export const dirOf = (locale: unknown): 'rtl' | 'ltr' => (typeof locale === 'string' && RTL.includes(locale.toLowerCase().split(/[-_]/)[0]) ? 'rtl' : 'ltr')

/** Sets the page up for who is looking: the language, the way it reads, and a television's screen. */
export function applyPage(hello: { locale?: unknown; device?: unknown }) {
  const root = document.documentElement
  if (typeof hello.locale === 'string' && /^[A-Za-z0-9_-]{2,35}$/.test(hello.locale)) root.lang = hello.locale.replace('_', '-')
  root.dir = dirOf(hello.locale)
  root.classList.toggle('tv-mode', hello.device === 'tv')
}
