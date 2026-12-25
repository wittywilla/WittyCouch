// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The view "play" of a module that plays with the shared player: joins the host's bridge, wears its
// theme, and shows the player for the game the page was opened for. It holds no token and asks only
// the module's own routes through the view bridge.
import { createRoot } from 'react-dom/client'
import Player from './Player.tsx'
import { applyPage, applyTheme, type Bridge, type PlayerHost } from './host.ts'
import type { Asked } from './control.ts'
import { connect } from './witty.js'

/**
 * Mounts the player in `#root`. `hostFor` gives the module's host for what the page was opened for, or null;
 * it may ask the module first, and what it throws is shown in place of the player.
 */
export async function mountPlayer(hostFor: (b: Bridge) => PlayerHost | null | Promise<PlayerHost | null>, missing: string) {
  const root = createRoot(document.getElementById('root') as HTMLElement)
  try {
    const witty = (await connect()) as Bridge & { on: (e: string, f: (t: unknown) => void) => void }
    applyPage(witty.hello)
    applyTheme(witty.hello.theme)
    witty.on('theme.changed', applyTheme)
    const asked: Asked = { current: null }
    witty.on('control', (m) => asked.current?.(String((m as { action?: unknown } | null)?.action)) ?? false)
    // The app's Back (its bar, the browser's, a phone's, a remote's) asks the player first.
    witty.on('back', () => asked.current?.('back') ?? false)
    const host = await hostFor(witty)
    if (!host) throw new Error(missing)
    root.render(<Player host={host} asked={asked} />)
  } catch (e) {
    root.render(<p role="alert" className="ml-fail">{e instanceof Error ? e.message : 'Something went wrong.'}</p>)
  }
}
