// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The pages of WittyCouch, checked without a browser:
//  - witty.json's views are the ones the build makes, in the folders they name, and each holds a page that
//    runs under a view's strict content rules: one module script, one stylesheet, no inline script or
//    style, and nothing loaded from outside;
//  - every route the pages call is one api.json documents, for a signed-in person, and the pages reach
//    nothing but the bridge: no request, no download of their own;
//  - the commands screens.json runs call routes api.json has, and the pages and views it names exist;
//  - the settings settings.json declares are the ones the module reads.
import { mkdtempSync, readFileSync, readdirSync, rmSync, statSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { buildViews, views } from './build.mjs'

const root = resolve(fileURLToPath(new URL('..', import.meta.url)))
const read = (f) => readFileSync(join(root, f), 'utf8')
const manifest = JSON.parse(read('witty.json'))
const api = JSON.parse(read('api.json'))
const screens = JSON.parse(read('screens.json'))
// The pages' code: this module's own, and the player it shares with WittyRigs.
const sources = ['src', 'web/player'].flatMap((d) => readdirSync(join(root, d)).filter((f) => /\.(tsx?|js)$/.test(f)).map((f) => `${d}/${f}`))
const operations = new Map()
for (const [path, item] of Object.entries(api.paths)) for (const [method, op] of Object.entries(item)) operations.set(op.operationId, { path, method, op })

test('witty.json declares the views the build makes, and the pages hold nothing a view may not load', async () => {
  assert.deepEqual(Object.keys(manifest.views).sort(), Object.keys(views).sort())
  const out = mkdtempSync(join(tmpdir(), 'wittycouch-'))
  try {
    await buildViews(out)
    for (const [name, v] of Object.entries(manifest.views)) {
      assert.equal(v.root, `web/dist/${name}`)
      assert.equal(v.title, views[name].title)
      assert.equal(v.fallback, false, 'apps without module views show the screens\' own lists')
      assert.deepEqual(readdirSync(join(out, name)).sort(), ['app.css', 'app.js', 'index.html'])
      const html = readFileSync(join(out, name, 'index.html'), 'utf8')
      assert.deepEqual([...html.matchAll(/<script\b[^>]*>/g)].map((m) => m[0]), ['<script type="module" src="./app.js">'], 'one module script')
      assert.ok(!/<script[^>]*>\s*[^<\s]/.test(html), 'no inline script')
      assert.ok(!/<style|\sstyle=|\son\w+=/i.test(html), 'no inline style or handler')
      assert.ok(!/(?:src|href)=["']?(?:https?:)?\/\//.test(html), 'nothing from outside')
      const css = readFileSync(join(out, name, 'app.css'), 'utf8')
      assert.ok(!/url\(\s*["']?(?:https?:)?\/\//.test(css) && !/@import/.test(css), 'the stylesheet loads nothing from outside')
      console.log(`page size: ${(statSync(join(out, name, 'app.js')).size / 1024).toFixed(0)} KiB (reported, not a limit)`)
    }
    assert.deepEqual(manifest.views.play.features, ['fullscreen', 'pointer-lock', 'gamepad', 'autoplay'])
  } finally {
    rmSync(out, { recursive: true, force: true })
  }
})

test('the player\'s view asks for what a game needs, and the manifest says why for everything', () => {
  for (const p of manifest.permissions) assert.ok(p.why.length > 20 && p.why.length <= 200, p.capability)
  assert.deepEqual(manifest.permissions.map((p) => p.capability), ['network', 'network.listen.lan', 'features.provide', 'data'])
  assert.equal(manifest.data.uninstall, 'ask')
  assert.equal(manifest.api, '7')
  assert.equal(manifest.processes.main.run, 'on-demand')
  assert.deepEqual(manifest.events.subscribe, [{ type: 'user.deleted', wake: true }])
})

test('every route the pages call is one api.json documents, for a signed-in person', () => {
  const used = new Set()
  for (const f of sources) for (const m of read(f).matchAll(/\.call(?:<[^()]*>)?\(\s*(?:'(\w+)'|OPS\.(\w+))/g)) used.add(m[1] ?? m[2])
  // The player's own are named in the host it is given, and called by the shared code (web/player/host.ts).
  for (const m of read('src/host.ts').matchAll(/\b(?:start|starting|cancelStart|webrtc|end): OPS\.(\w+)/g)) used.add(m[1])
  const ops = new Map([...read('src/host.ts').matchAll(/(\w+): '(couch\w+)'/g)].map((m) => [m[1], m[2]]))
  const names = [...used].map((n) => ops.get(n) ?? n).sort()
  assert.deepEqual(names, ['couchAddHost', 'couchEnd', 'couchPlay', 'couchStartCancel', 'couchStarting', 'couchWebrtc'])
  for (const n of names) assert.equal(operations.get(n)?.op['x-witty-auth'], 'user', n)
  assert.ok(operations.get('couchEnd').op.parameters.some((p) => p.name === 'quit'), 'ending can quit the game')
  assert.match(read('web/player/host.ts'), /quit: 1/)
})

test('the pages reach nothing but the bridge', () => {
  for (const f of sources.filter((f) => f !== 'web/player/witty.js')) {
    const text = read(f)
    assert.ok(!/\bfetch\(|XMLHttpRequest|WebSocket|EventSource|sendBeacon|sessionStorage|localStorage|indexedDB|document\.cookie|createObjectURL|\.download\b|window\.open/.test(text), `${f} makes no request of its own`)
  }
  for (const f of ['src/add.css', 'web/player/player.css']) assert.ok(!/@import|url\(\s*["']?(?:https?:)?\/\//.test(read(f)), f)
  // The stream itself is the one thing a page opens besides the bridge: WebRTC to this server.
  assert.match(read('web/player/Player.tsx'), /new RTCPeerConnection\(\)/, 'no STUN or TURN server of its own is named')
})

test('web/player/witty.js is the SDK bridge, with params and close', () => {
  const bridge = read('web/player/witty.js')
  assert.ok(/get params\(\)/.test(bridge) && /ask\('close'/.test(bridge))
})

test('the commands screens.json declares are the ones the module answers, each named for this module', () => {
  const rust = readFileSync(join(root, 'crates/wittycouch/src/sources.rs'), 'utf8')
  const answered = [...rust.matchAll(/CMD_\w+: &str = "(wittycouch:[\w.]+)"/g)].map((m) => m[1])
  for (const c of screens.commands) {
    assert.ok(c.op.startsWith('wittycouch:'), c.op)
    assert.ok(c.label && c.description, `${c.op} says what it does`)
  }
  assert.deepEqual(screens.commands.map((c) => c.op).sort(), answered.sort())
})

test('the screens name views and pages that exist, and the play page is the fullscreen one', () => {
  const pages = new Map(screens.pages.map((p) => [p.id, p]))
  const walk = (s, f) => { f(s); (s.children ?? []).forEach((c) => walk(c, f)) }
  for (const p of screens.pages) for (const s of p.sections) walk(s, (n) => {
    if (n.component === 'NativeView') assert.ok(manifest.views[n.props.view.replace('wittycouch.', '')], n.props.view)
    if (n.source) assert.ok(screens.sources.some((x) => x.type === n.source.type), n.source.type)
  })
  assert.equal(pages.get('wittycouch-play').frame, 'fullscreen')
  assert.ok(screens.navigation.every((n) => pages.has(n.page)))
  // Rows route to pages that are there: the Rust side builds them as /page/<id>.
  const rust = readFileSync(join(root, 'crates/wittycouch/src/sources.rs'), 'utf8')
  for (const m of rust.matchAll(/PAGE_\w+: &str = "([\w-]+)"/g)) assert.ok(pages.has(m[1]), m[1])
})

test('the settings settings.json declares are the ones the module reads', () => {
  const settings = JSON.parse(read('settings.json'))
  const rust = ['settings.rs', 'play.rs'].map((f) => readFileSync(join(root, 'crates/wittycouch/src', f), 'utf8')).join('\n')
  for (const k of Object.keys(settings.properties)) assert.match(rust, new RegExp(`"${k}"`), `${k} is read`)
  assert.equal(settings.properties.maxStreams.default, 2)
  assert.deepEqual([settings.properties.maxStreams.minimum, settings.properties.maxStreams.maximum], [1, 16])
  assert.equal(settings.properties.access.default, 'adults')
})

test('the play settings are each person\'s own, and the page keeps them with the module, not in its own storage', () => {
  const settings = JSON.parse(read('settings.json'))
  for (const k of ['playHeight', 'playFrameRate', 'playBitrate']) {
    assert.equal(settings.properties[k]['x-witty-scope'], 'person', k)
    assert.ok(!settings.properties[k].default, `${k}: not chosen (none, or 0 for Automatic) until someone does, so the device's own default holds`)
  }
  assert.deepEqual(settings.properties.playHeight.oneOf.map((o) => o.const), [0, 720, 1080, 1440, 2160])
  assert.deepEqual(settings.properties.playFrameRate.oneOf.map((o) => o.const), [0, 30, 60, 90, 120])
  assert.deepEqual([settings.properties.playBitrate.minimum, settings.properties.playBitrate.maximum], [2000, 150000])
  assert.match(read('web/player/host.ts'), /settings\.get\(\)/)
  assert.match(read('web/player/host.ts'), /settings\.save\(/)
  assert.match(read('web/player/Player.tsx'), /host\.keep\(/)
  assert.ok(!/PREF_KEY|loadPrefs|savePrefs|localStorage/.test(read('web/player/Player.tsx') + read('web/player/prefs.ts')), 'no storage of its own')
})
