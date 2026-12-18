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
const sources = readdirSync(join(root, 'src')).filter((f) => /\.(tsx?|js)$/.test(f))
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
      assert.ok(statSync(join(out, name, 'app.js')).size < 400 * 1024, 'the page stays small')
    }
    assert.deepEqual(manifest.views.play.features, ['fullscreen', 'pointer-lock', 'gamepad', 'autoplay'])
  } finally {
    rmSync(out, { recursive: true, force: true })
  }
})

test('the player\'s view asks for what a game needs, and the manifest says why for everything', () => {
  for (const p of manifest.permissions) assert.ok(p.why.length > 20 && p.why.length <= 200, p.capability)
  assert.deepEqual(manifest.permissions.map((p) => p.capability), ['network', 'network.listen.lan', 'data'])
  assert.equal(manifest.data.uninstall, 'ask')
  assert.equal(manifest.api, '7')
  assert.equal(manifest.processes.main.run, 'on-demand')
  assert.deepEqual(manifest.events.subscribe, [{ type: 'user.deleted', wake: true }])
})

test('every route the pages call is one api.json documents, for a signed-in person', () => {
  const used = new Set()
  for (const f of sources) for (const m of read(`src/${f}`).matchAll(/\.call(?:<[^()]*>)?\(\s*(?:'(\w+)'|OPS\.(\w+))/g)) used.add(m[1] ?? m[2])
  const ops = new Map([...read('src/host.ts').matchAll(/(\w+): '(couch\w+)'/g)].map((m) => [m[1], m[2]]))
  const names = [...used].map((n) => ops.get(n) ?? n).sort()
  assert.deepEqual(names, ['couchAddHost', 'couchEnd', 'couchFind', 'couchPlay', 'couchWebrtc'])
  for (const n of names) assert.equal(operations.get(n)?.op['x-witty-auth'], 'user', n)
  assert.ok(operations.get('couchEnd').op.parameters.some((p) => p.name === 'quit'), 'ending can quit the game')
  assert.match(read('src/host.ts'), /quit: 1/)
})

test('the pages reach nothing but the bridge', () => {
  for (const f of sources.filter((f) => f !== 'witty.js')) {
    const text = read(`src/${f}`)
    assert.ok(!/\bfetch\(|XMLHttpRequest|WebSocket|EventSource|sendBeacon|sessionStorage|localStorage|indexedDB|document\.cookie|createObjectURL|\.download\b|window\.open/.test(text), `src/${f} makes no request of its own`)
  }
  for (const f of ['add.css', 'player.css']) assert.ok(!/@import|url\(\s*["']?(?:https?:)?\/\//.test(read(`src/${f}`)), f)
  // The stream itself is the one thing a page opens besides the bridge: WebRTC to this server.
  assert.match(read('src/Player.tsx'), /new RTCPeerConnection\(\)/, 'no STUN or TURN server of its own is named')
})

test('src/witty.js is the SDK bridge, with params and close', () => {
  const bridge = read('src/witty.js')
  assert.ok(/params:\s*hello\.params/.test(bridge) && /ask\('close'/.test(bridge))
})

test('the commands screens.json runs call routes api.json has, with the placeholders their paths need', () => {
  for (const c of screens.commands) {
    const r = operations.get(c.call)
    assert.ok(r, `${c.op} calls ${c.call}`)
    assert.ok(c.op.startsWith('wittycouch.'))
    for (const p of r.path.matchAll(/\{(\w+)\}/g)) assert.equal(p[1], 'id', `${c.op}: the page gives the PC as id`)
  }
  assert.deepEqual(screens.commands.map((c) => c.call).sort(), ['couchAddHost', 'couchAppsRefresh', 'couchPair', 'couchPairCancel', 'couchQuit', 'couchRemoveHost', 'couchWake'])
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
    assert.equal(settings.properties[k].default, undefined, `${k}: unset until chosen, so the device's own default holds`)
  }
  assert.deepEqual(settings.properties.playHeight.oneOf.map((o) => o.const), [720, 1080, 1440, 2160])
  assert.deepEqual(settings.properties.playFrameRate.oneOf.map((o) => o.const), [30, 60, 90, 120])
  assert.deepEqual([settings.properties.playBitrate.minimum, settings.properties.playBitrate.maximum], [2000, 150000])
  assert.match(read('src/host.ts'), /settings\.get\(\)/)
  assert.match(read('src/host.ts'), /settings\.save\(/)
  assert.match(read('src/Player.tsx'), /host\.keep\(/)
  assert.ok(!/PREF_KEY|loadPrefs|savePrefs|localStorage/.test(read('src/Player.tsx') + read('src/prefs.ts')), 'no storage of its own')
})
