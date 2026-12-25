// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// Moving through the player's panels with a remote's or keyboard's arrows and with a controller. The app
// around the page can't reach into it, so the panels do this themselves. Checked by tests/nav.test.mjs.

export type Step = 'up' | 'down' | 'left' | 'right' | 'press' | 'back'

/** The names a keyboard's Esc and a remote's Back go by. */
export const BACK_KEYS = ['Escape', 'GoBack', 'BrowserBack', 'Back', 'XF86Back']

/** A standard pad's buttons that mean something in a panel. */
const PAD_STEPS: [number, Step][] = [[12, 'up'], [13, 'down'], [14, 'left'], [15, 'right'], [0, 'press'], [1, 'back']]

/** What the controllers hold down now, as steps: buttons, and the left stick pushed well over. */
export function padSteps(pads: readonly ({ buttons: readonly { pressed: boolean }[]; axes: readonly number[] } | null)[]): Set<Step> {
  const held = new Set<Step>()
  for (const p of pads) {
    if (!p) continue
    for (const [i, step] of PAD_STEPS) if (p.buttons[i]?.pressed) held.add(step)
    const x = p.axes[0] ?? 0, y = p.axes[1] ?? 0
    if (y < -0.6) held.add('up')
    if (y > 0.6) held.add('down')
    if (x < -0.6) held.add('left')
    if (x > 0.6) held.add('right')
  }
  return held
}

/** Where focus goes from `at` of `count` things, going round; from nowhere it is the first. */
export const nextIndex = (at: number, count: number, by: 1 | -1) => (at < 0 ? 0 : (at + by + count) % count)

const panelItems = () => [...document.querySelectorAll<HTMLElement>('.ml-panel button:not(:disabled), .ml-panel select, .ml-panel input')]

/** Does a step in the panel that is showing; `back` is the caller's. False leaves the key to the page. */
export function walk(step: Exclude<Step, 'back'>): boolean {
  const items = panelItems()
  if (!items.length) return false
  const at = items.indexOf(document.activeElement as HTMLElement)
  const el = items[at]
  if (step === 'press') {
    if (el) el.click()
    else items[0].focus()
    return true
  }
  const forward = step === 'down' || step === 'right'
  // Left and right change a choice or a slider; anywhere else they move as up and down do.
  if (step === 'left' || step === 'right') {
    if (el instanceof HTMLSelectElement) {
      const to = Math.max(0, Math.min(el.options.length - 1, el.selectedIndex + (forward ? 1 : -1)))
      if (to !== el.selectedIndex) { el.selectedIndex = to; el.dispatchEvent(new Event('change', { bubbles: true })) }
      return true
    }
    if (el instanceof HTMLInputElement) {
      if (forward) el.stepUp()
      else el.stepDown()
      el.dispatchEvent(new Event('input', { bubbles: true }))
      return true
    }
  }
  items[nextIndex(at, items.length, forward ? 1 : -1)].focus()
  return true
}

/**
 * Reads the controllers while a panel shows and calls `on` for each new press. What was already held when
 * the panel opened (the buttons that opened it) counts only once it has been let go. Returns a stop.
 */
export function watchPads(on: (s: Step) => void): () => void {
  let before: Set<Step> | null = null
  const timer = window.setInterval(() => {
    if (document.hidden || !navigator.getGamepads) return
    const held = padSteps([...navigator.getGamepads()])
    if (before) for (const s of held) if (!before.has(s)) on(s)
    before = held
  }, 50)
  return () => clearInterval(timer)
}
