// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What works on each device (the old plan.go's tests, for the page's own plan.ts), and that a game's
// name stays one word in each shell.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { test } from 'node:test'
import { commandLine, detect, installFor, moonlightArgs, pairArgs, plan, quoted, setupSteps } from '../src/plan.ts'

const target = () => ({ rigName: 'Living Room', address: '192.168.1.20', port: 0, uuid: 'abc', appId: 7, appName: 'Space Game' })
const kinds = (ms) => ms.map((m) => m.kind).join(',')
const dev = (client, os) => ({ client, os })

test('what is offered on each device', () => {
  for (const [d, inPage, want] of [
    [dev('desktop', 'windows'), false, 'command,steps'],
    [dev('desktop', 'linux'), true, 'client,command,steps'],
    [dev('browser', 'windows'), false, 'command,steps'],
    [dev('browser', 'mac'), true, 'client,command,steps'],
    [dev('browser', 'android'), false, 'steps'],
    [dev('browser', 'ios'), true, 'client,steps'],
    [dev('android', 'android'), false, 'intent,steps'],
    [dev('android', 'androidtv'), false, 'intent,steps'],
    [dev('android', 'firetv'), false, 'intent,steps'],
    [dev('apple', 'ios'), false, 'steps'],
    [dev('apple', 'tvos'), false, 'steps'],
    [dev('apple', 'tvos'), true, 'steps'],
  ]) assert.equal(kinds(plan(d, target(), inPage)), want, JSON.stringify(d))
  const [i] = plan(dev('android', 'androidtv'), target(), false)
  assert.deepEqual([i.package, i.activity, i.extras.UUID, i.extras.AppId], ['com.limelight', 'com.limelight.ShortcutTrampoline', 'abc', '7'])
  const away = { ...target(), address: '' }
  assert.equal(kinds(plan(dev('desktop', 'windows'), away, false)), '', 'away with nothing to connect to')
  assert.equal(kinds(plan(dev('browser', 'windows'), away, true)), 'client', 'away with the page')
  assert.equal(plan(dev('browser', 'mac'), target(), true, 'Click first.')[0].note, 'Click first.')
})

test('a hostile game name never reaches a command line as an option', () => {
  for (const name of ['--quit-after', '-x', 'a\nb', '', 'a\0b']) {
    const t = { ...target(), appName: name }
    assert.equal(moonlightArgs(t), null, JSON.stringify(name))
    assert.ok(!kinds(plan(dev('desktop', 'windows'), t, false)).includes('command'), JSON.stringify(name))
  }
  const t = { ...target(), appName: `It's; rm -rf / $(x) "y"` }
  assert.equal(plan(dev('browser', 'linux'), t, false)[0].text, `moonlight 'stream' '192.168.1.20' 'It'\\''s; rm -rf / $(x) "y"'`)
  assert.equal(moonlightArgs({ ...target(), port: 48000 })[1], '192.168.1.20:48000')
  assert.equal(moonlightArgs({ ...target(), port: 48000, address: 'fd00::1' })[1], '[fd00::1]:48000')
  assert.equal(moonlightArgs({ ...target(), port: 0, address: 'fd00::1' })[1], '[fd00::1]')
  assert.equal(moonlightArgs({ ...target(), port: 47989 })[1], '192.168.1.20')
  assert.equal(pairArgs('-x', 0, '1234'), null)
  assert.equal(pairArgs('pc', 0, '12'), null)
  assert.deepEqual(pairArgs('pc', 0, '1234'), ['pair', 'pc', '--pin', '1234'])
})

const names = ["It's; exit 9", 'x\u2019; exit 9; \u2019', 'x\u2018; exit 9; \u2018', 'x\u201a; exit 9; \u201a', 'x\u201b; exit 9; \u201b', "\u2019''\u2018", '$(exit 9) "y"']

test('a game name stays one word to a POSIX shell', (t) => {
  const sh = spawnSync('sh', ['-c', 'true'])
  if (sh.error) return t.skip('no sh')
  for (const name of names) {
    const out = spawnSync('sh', ['-c', 'printf %s ' + quoted('linux', name)])
    assert.equal(out.stdout.toString(), name, JSON.stringify(name))
  }
})

test('a game name stays one word to PowerShell', (t) => {
  const ps = spawnSync('powershell', ['-NoProfile', '-Command', '1'])
  if (ps.error) {
    // Without it, the doubling rule is checked directly: every kind of quote is doubled, so none ends the word.
    for (const name of names) {
      const q = quoted('windows', name)
      const inner = q.slice(1, -1)
      assert.ok(!/(?<!')'(?!')|(?<![\u2018])\u2018(?!\u2018)|(?<![\u2019])\u2019(?!\u2019)/.test(inner.replaceAll("''", '').replaceAll('\u2018\u2018', '').replaceAll('\u2019\u2019', '').replaceAll('\u201a\u201a', '').replaceAll('\u201b\u201b', '')), JSON.stringify(name))
    }
    return t.skip('no powershell: the quoting rule was checked on its own')
  }
  for (const name of names) {
    const line = Buffer.from(commandLine('windows', ['stream', 'pc', name])).toString('base64')
    const script = `$errs=$null;$toks=$null;$a=[System.Management.Automation.Language.Parser]::ParseInput([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('${line}')),[ref]$toks,[ref]$errs);$p=$a.EndBlock.Statements;if($errs.Count -or $p.Count -ne 1){'statements='+$p.Count;exit};$e=$p[0].PipelineElements[0].CommandElements;$e.Count;[Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($e[$e.Count-1].Value))`
    const lines = spawnSync('powershell', ['-NoProfile', '-NonInteractive', '-Command', script]).stdout.toString().split(/\s+/).filter(Boolean)
    assert.equal(lines[0], '4', JSON.stringify(name))
    assert.equal(Buffer.from(lines[1], 'base64').toString(), name)
  }
})

test('every quote that ends a PowerShell word is doubled', () => {
  assert.equal(quoted('windows', "a'b"), "'a''b'")
  for (const c of ['\u2018', '\u2019', '\u201a', '\u201b']) assert.equal(quoted('windows', 'x' + c), `'x${c}${c}'`)
})

test('the install links are the clients\' own projects', () => {
  for (const os of ['windows', 'mac', 'linux', 'android', 'androidtv', 'firetv', 'ios', 'tvos', 'chromeos']) {
    const i = installFor(os)
    assert.ok(i && i.license === 'GPL-3.0' && i.source.startsWith('https://github.com/moonlight-stream/') && i.url.startsWith('https://'), os)
  }
  assert.equal(installFor('toaster'), null)
})

test('setting up a device says where to type the address', () => {
  assert.ok(setupSteps('Den', 'fd00::1', 48000)[1].includes('[fd00::1]:48000'))
  assert.equal(setupSteps('Den', '10.0.0.2', 0).length, 4)
})

test('a device is told from the browser\'s words', () => {
  assert.equal(detect('Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/120').os, 'windows')
  assert.equal(detect('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Safari/605', 5).os, 'ios')
  assert.equal(detect('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Safari/605', 0).os, 'mac')
  assert.equal(detect('Mozilla/5.0 (X11; Linux x86_64) Firefox/120').os, 'linux')
  assert.equal(detect('Mozilla/5.0 (Linux; Android 14; Pixel 8) Chrome/120 Mobile').os, 'android')
  assert.equal(detect('Mozilla/5.0 (Linux; Android 12; BRAVIA 4K TV) Chrome/120').os, 'androidtv')
  assert.equal(detect('Mozilla/5.0 (Linux; Android 9; AFTMM Build/PS7) Silk/90').os, 'firetv')
  assert.equal(detect('Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) Chrome/120').os, 'chromeos')
})
