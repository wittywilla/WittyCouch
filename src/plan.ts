// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// What works on each device: playing in the page, and handing over to a separately installed client
// app where a page can't play. The client apps are other people's projects (GPL-3.0): this only
// links to them, never bundles or re-hosts them, and passes a game's name to them with care, as
// the names are free text set on the PC. Checked by tests/plan.test.mjs.

export type Device = { client: 'browser' | 'desktop' | 'android' | 'apple'; os: string }

export type Target = {
  rigName: string
  /** What this device should use from where it is now; empty if nothing works from here. */
  address: string
  /** The base port, 0 for the usual one. */
  port: number
  uuid: string
  appId: number
  appName: string
}

export type Method = {
  kind: 'client' | 'command' | 'intent' | 'steps'
  label: string
  oneClick?: boolean
  note?: string
  args?: string[]
  text?: string
  package?: string
  activity?: string
  extras?: Record<string, string>
  steps?: string[]
}

export type Install = { name: string; url: string; note?: string; license: string; source: string }

export const ANDROID_PACKAGE = 'com.limelight'
export const ANDROID_ACTIVITY = 'com.limelight.ShortcutTrampoline'
export const DEFAULT_PORT = 47989

const GPL = 'GPL-3.0'
const QT_SOURCE = 'https://github.com/moonlight-stream/moonlight-qt'
const ANDROID_SOURCE = 'https://github.com/moonlight-stream/moonlight-android'
const IOS_SOURCE = 'https://github.com/moonlight-stream/moonlight-ios'
const PLAY_STORE = 'https://play.google.com/store/apps/details?id=com.limelight'
const APP_STORE = 'https://apps.apple.com/us/app/moonlight-game-streaming/id1000551566'

/** Where to get the client app for an OS, from its own project's page or store listing. */
export function installFor(os: string): Install | null {
  switch (os) {
    case 'windows':
    case 'mac':
    case 'linux':
      return { name: 'Moonlight for ' + { windows: 'Windows', mac: 'Mac', linux: 'Linux' }[os], url: QT_SOURCE + '/releases/latest', license: GPL, source: QT_SOURCE }
    case 'android':
    case 'androidtv':
      return { name: 'Moonlight for Android', url: PLAY_STORE, license: GPL, source: ANDROID_SOURCE, note: 'Android TV and Google TV have it too: search the TV\'s Play Store for Moonlight.' }
    case 'firetv':
      return { name: 'Moonlight for Fire TV', url: 'https://www.amazon.com/gp/product/B00JK4MFN2', license: GPL, source: ANDROID_SOURCE }
    case 'ios':
      return { name: 'Moonlight for iPhone and iPad', url: APP_STORE, license: GPL, source: IOS_SOURCE }
    case 'tvos':
      return { name: 'Moonlight for Apple TV', url: APP_STORE, license: GPL, source: IOS_SOURCE, note: 'On the Apple TV, open the App Store and search for Moonlight.' }
    case 'chromeos':
      return { name: 'Moonlight for Android', url: PLAY_STORE, license: GPL, source: ANDROID_SOURCE, note: 'Chromebooks that run Android apps use the Android version.' }
    default:
      return null
  }
}

/** Nothing a program could read as an option, and no line breaks to mislead someone copying a command. */
export function cleanArg(s: string): boolean {
  return s !== '' && !s.startsWith('-') && !/[\r\n\0]/.test(s)
}

const POWERSHELL_QUOTES: Record<string, string> = { "'": "''", '\u2018': '\u2018\u2018', '\u2019': '\u2019\u2019', '\u201a': '\u201a\u201a', '\u201b': '\u201b\u201b' }

/**
 * One word of a command line to paste. PowerShell ends a quoted word at curly quotes too, and
 * doubling is its way of keeping any of them; a POSIX shell has no way inside single quotes, and
 * needs the quote stepped out of.
 */
export function quoted(os: string, s: string): string {
  if (os === 'windows') return "'" + [...s].map((c) => POWERSHELL_QUOTES[c] ?? c).join('') + "'"
  return "'" + s.replaceAll("'", "'\\''") + "'"
}

export function withPort(address: string, port: number): string {
  if (address.includes(':')) address = '[' + address + ']'
  return port <= 0 || port === DEFAULT_PORT ? address : address + ':' + port
}

/** The arguments that start a game with the desktop client app, or null when the name can't be passed safely. */
export function moonlightArgs(t: Target): string[] | null {
  if (!cleanArg(t.address) || !cleanArg(t.appName)) return null
  return ['stream', withPort(t.address, t.port), t.appName]
}

/** The arguments that make the client app ask a PC to pair, with a PIN chosen beforehand. */
export function pairArgs(address: string, port: number, pin: string): string[] | null {
  if (!cleanArg(address) || pin.length !== 4) return null
  return ['pair', withPort(address, port), '--pin', pin]
}

export function commandLine(os: string, args: string[]): string {
  let prog = 'moonlight'
  if (os === 'windows') prog = "& 'C:\\Program Files\\Moonlight Game Streaming\\Moonlight.exe'"
  else if (os === 'mac') prog = '/Applications/Moonlight.app/Contents/MacOS/Moonlight'
  return [prog, ...args.map((a) => quoted(os, a))].join(' ')
}

const manualSteps = (t: Target) => ['Open the Moonlight app.', 'Choose ' + t.rigName + '.', 'Choose ' + t.appName + '.']

/** What really works on this device, best first. Playing in the page comes first wherever a device can run it. */
export function plan(d: Device, t: Target, inPage: boolean, clientNote = ''): Method[] {
  const out: Method[] = []
  if (inPage && d.os !== 'tvos') out.push({ kind: 'client', label: 'Play here', oneClick: true, ...(clientNote ? { note: clientNote } : {}) })
  // Away from home with no VPN address: the client app has nothing it could connect to.
  if (t.address === '') return out
  const args = moonlightArgs(t)
  if (d.client === 'desktop' && args) out.push({ kind: 'command', label: 'Open in Moonlight', oneClick: true, args })
  else if (d.client === 'android' && t.uuid !== '') {
    out.push({
      kind: 'intent', label: 'Open in Moonlight', oneClick: true, package: ANDROID_PACKAGE, activity: ANDROID_ACTIVITY,
      extras: { UUID: t.uuid, AppId: String(t.appId), AppName: t.appName },
      note: 'Moonlight has to know this PC already: pair it once inside Moonlight.',
    })
  }
  // A browser can't start the client app, which has no link scheme on any platform. On a
  // computer it can at least offer the line that does it.
  if (d.client === 'browser' && args && ['windows', 'mac', 'linux'].includes(d.os)) {
    out.push({
      kind: 'command', label: 'Copy the Moonlight command', args, text: commandLine(d.os, args),
      note: "Browsers can't open Moonlight by themselves. Paste this in a terminal, or open Moonlight and choose the game.",
    })
  }
  out.push({ kind: 'steps', label: 'Open it in Moonlight yourself', steps: manualSteps(t) })
  return out
}

/** How a device pairs with a PC the first time, in words for that device. */
export function setupSteps(rigName: string, address: string, port: number): string[] {
  const where = withPort(address, port)
  return [
    "Install Moonlight on this device if it isn't there yet.",
    'Open Moonlight. ' + rigName + " should appear by itself on your home network. If it doesn't, add a PC by address and type " + where + '.',
    'Choose ' + rigName + '. Moonlight shows a four-digit PIN.',
    'Ask whoever runs this server to type that PIN in Settings, Game streaming, or type it yourself in Sunshine on that PC.',
  ]
}

/** What kind of device this page is on, from the browser's own words. */
export function detect(ua: string, touch = 0): Device {
  const u = ua.toLowerCase()
  let os = 'other'
  if (/aft[a-z]*\b|fire tv/.test(u)) os = 'firetv'
  else if (/android/.test(u) && /tv|aft/.test(u)) os = 'androidtv'
  else if (/android/.test(u)) os = 'android'
  else if (/iphone|ipad|ipod/.test(u) || (/macintosh/.test(u) && touch > 1)) os = 'ios'
  else if (/cros/.test(u)) os = 'chromeos'
  else if (/windows/.test(u)) os = 'windows'
  else if (/mac os x|macintosh/.test(u)) os = 'mac'
  else if (/linux|x11/.test(u)) os = 'linux'
  return { client: 'browser', os }
}
