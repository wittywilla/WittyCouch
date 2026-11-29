// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// WittyCouch's web part, checked without a browser: every screen integration.json claims is one
// register() hands over, and the other way round, and every part of the app a screen imports
// (@wms/app/<path>) is one the app shares with modules (WittyModule kit/web/app-exports.json, from
// WITTYMODULE or ../WittyModule). Builds register() with esbuild, with stand-ins for the app.
import { existsSync, readFileSync, readdirSync, rmSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { build } from 'esbuild'

const root = resolve(fileURLToPath(new URL('..', import.meta.url)))
const integration = JSON.parse(readFileSync(join(root, 'integration.json'), 'utf8'))
const kit = [process.env.WITTYMODULE, join(root, '../WittyModule'), join(root, '../s14-WittyModule')].filter(Boolean).find((d) => existsSync(join(d, 'kit/web/app-exports.json')))

test('every @wms/app import is one the app shares', { skip: !kit && 'no WittyModule checkout' }, () => {
  const shared = JSON.parse(readFileSync(join(kit, 'kit/web/app-exports.json'), 'utf8')).app
  const dir = join(root, 'web/app')
  for (const f of readdirSync(dir).filter((n) => /\.tsx?$/.test(n))) {
    const src = readFileSync(join(dir, f), 'utf8')
    for (const m of src.matchAll(/import\s+(?:(\w+)\s*,?\s*)?(?:\{([^}]*)\})?\s*from\s+'@wms\/app\/([^']+)'/g)) {
      const [, def, named, path] = m
      assert.ok(shared[path], `${f}: @wms/app/${path} isn't shared with modules`)
      if (def) assert.ok(shared[path].includes('default'), `${f}: @wms/app/${path} has no default export`)
      for (const n of (named || '').split(',').map((s) => s.trim().replace(/^type\s+/, '').split(/\s+as\s+/)[0]).filter(Boolean)) {
        if ((named || '').includes(`type ${n}`)) continue
        assert.ok(shared[path].includes(n), `${f}: @wms/app/${path} doesn't export ${n}`)
      }
    }
  }
})

test('register() hands over what integration.json claims', async () => {
  const out = join(root, 'web/app/.register.tmp.mjs')
  const stub = { name: 'stubs', setup(b) {
    b.onResolve({ filter: /^@wms\/app\/|^react-router-dom$|^\.\/(Couch|Settings)$/ }, (a) => ({ path: a.path, namespace: 'stub' }))
    b.onLoad({ filter: /.*/, namespace: 'stub' }, () => ({ contents: 'export default () => null; export const Spinner = () => null', loader: 'js' }))
  } }
  await build({ entryPoints: [join(root, 'web/app/register.tsx')], outfile: out, bundle: true, format: 'esm', platform: 'node', jsx: 'automatic', logLevel: 'warning', plugins: [stub], external: ['react', 'react/jsx-runtime'] })
  try {
    const { register } = await import(pathToFileURL(out).href)
    const r = register({})
    assert.deepEqual(Object.keys(r.routes).sort(), integration.web.routes.map((x) => x.path).sort())
    assert.deepEqual(Object.keys(r.settings).sort(), integration.web.settings.map((x) => x.id).sort())
  } finally {
    rmSync(out, { force: true })
  }
})

// In TV mode the note's "See Settings, Game PCs." link was 23 pixels high, too small to land on with
// a remote (the layout check's tv-target).
test('a link in a note is a remote\'s size in TV mode', () => {
  const css = readFileSync(join(root, 'web/app/couch.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
  const rule = [...css.matchAll(/([^{}]+)\{([^}]*)\}/g)].find((m) => /html\.tv-mode\s+\.rig-note\s+a\b/.test(m[1]))
  assert.ok(rule && /min-height:\s*48px/.test(rule[2]) && /min-width:\s*48px/.test(rule[2]), 'no 48px rule for .rig-note links in TV mode')
})
