// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

// The view bridge: how a module's page talks to the app around it. The page holds no token. It
// asks, and the host makes the call as the person looking at it.

/** An error of a call, with the problem the host or module gave. */
export class WittyError extends Error {
  /** @param {{ message: string, data?: { code: string, status: number, fix?: string } }} e */
  constructor(e) {
    super(e.message)
    this.name = 'WittyError'
    this.problem = e.data
  }
}

/**
 * Connects to the host. It fails after `timeout` milliseconds, which is what happens when the page
 * isn't in a host's frame.
 */
export async function connect({ timeout = 10000 } = {}) {
  const port = await new Promise((resolve, reject) => {
    const late = setTimeout(() => {
      removeEventListener('message', heard)
      reject(new WittyError({ message: "No host answered. Open this page with: witty dev" }))
    }, timeout)
    const heard = (e) => {
      if (e.source !== parent || e.data?.witty !== 7 || !e.ports[0]) return
      clearTimeout(late)
      removeEventListener('message', heard)
      resolve(e.ports[0])
    }
    addEventListener('message', heard)
  })

  let last = 0
  const waiting = new Map()
  const listeners = new Map()
  port.onmessage = ({ data: m }) => {
    if (m?.jsonrpc !== '2.0') return
    if (m.method) {
      for (const f of listeners.get(m.method) ?? []) f(m.params)
      return
    }
    const w = waiting.get(m.id)
    if (!waiting.delete(m.id)) return
    if (m.error) w.reject(new WittyError(m.error))
    else w.resolve(m.result)
  }
  const ask = (method, params) =>
    new Promise((resolve, reject) => {
      const id = ++last
      waiting.set(id, { resolve, reject })
      port.postMessage({ jsonrpc: '2.0', id, method, ...(params && { params }) })
    })

  const hello = await ask('hello')
  return {
    /** Who is looking, in which language and theme, and what opened the view. */
    hello,
    /**
     * What the page that placed the view gave it, such as `{ library: "12" }`: an object of at
     * most 16 KB, empty when nothing was given.
     * @type {Record<string, unknown>}
     */
    params: hello.params ?? {},
    /** Calls one of the module's own routes, by its operationId. */
    call: (operation, { path, query, body } = {}) =>
      ask('call', { operation, ...(path && { path }), ...(query && { query }), ...(body !== undefined && { body }) }),
    /** Opens another page, view, item or library in the app. */
    navigate: (to) => ask('navigate', to),
    /** Plays an item. */
    play: (item, position) => ask('play', { item, ...(position !== undefined && { position }) }),
    /** Shows a short message in the app. */
    notify: (text, tone = 'info') => ask('notify', { text: String(text).slice(0, 200), tone }),
    /**
     * The address of an item's picture, to use as an image's `src`: `{ url }`. It works for at
     * most 10 minutes, for this person only, and only if they may see the item; ask again when
     * it has run out. `kind` is "primary" (the default), "backdrop" or "thumb", and `width` at
     * most 4096.
     * @param {string} item
     * @param {{ kind?: 'primary' | 'backdrop' | 'thumb', width?: number }} [opts]
     * @returns {Promise<{ url: string }>}
     */
    image: (item, { kind, width } = {}) =>
      ask('image', { item, ...(kind && { kind }), ...(width !== undefined && { width: Math.min(4096, Math.max(1, Math.round(width))) }) }),
    /** Asks for a height, for a view inside another page. */
    resize: (height) => ask('resize', { height: Math.round(height) }),
    /**
     * Closes the view. A view that gives something (`views.<name>.gives` in the manifest) says
     * what it gave as `result`: any JSON, at most 64 KB written out, which the host hands to
     * whoever opened the view. A view that gives `"folders"` closes with `{ folders: [paths] }`.
     * @param {unknown} [result]
     */
    close: (result) => {
      if (result === undefined) return ask('close')
      if (new TextEncoder().encode(JSON.stringify(result) ?? '').length > 65536) return Promise.reject(new WittyError({ message: 'The result is more than 64 KB' }))
      return ask('close', { result })
    },
    /**
     * Saves a file the view made (a CSV, a JSON export) for the person looking. A view's frame
     * can't download anything itself, so the host does: it asks the person where to put the file,
     * or downloads it under this name. `text` is at most 8 MB. Answers `{ saved }`, which is false
     * when the person said no.
     * @param {string} name a file name with no folder, at most 120 characters
     * @param {string} type a media type, such as "text/csv; charset=utf-8"
     * @param {string} text
     * @returns {Promise<{ saved: boolean }>}
     */
    save: (name, type, text) => {
      if (new TextEncoder().encode(String(text)).length > 8 * 1024 * 1024) return Promise.reject(new WittyError({ message: 'The file is more than 8 MB' }))
      return ask('save', { name, type, text: String(text) })
    },
    /** Hears theme.changed, visibility, back or message. Returns a function that stops it. */
    on(name, f) {
      if (!listeners.has(name)) listeners.set(name, new Set())
      listeners.get(name).add(f)
      return () => listeners.get(name).delete(f)
    },
  }
}
