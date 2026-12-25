// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import { buttonMessage, keyMessage, moveMessage, padMessage, Pads, positionMessage, scrollMessage, TOUCH_BUTTONS, vkFor } from './input.ts'
import { END_REASONS, HEIGHTS, choose, defaultBitrate, suitedPrefs, toSettings, widthFor, type Prefs } from './prefs.ts'
import { Reconnector, START_LIMIT, type Link, type Verdict } from './session.ts'
import { describe, readStats, type Counters, type Sample } from './stats.ts'
import { advance, ladder, start as startQuality, type Level, type Quality } from './quality.ts'
import type { PlayerHost, StartPhase, StreamRequest } from './host.ts'
import { control, isBack, takes, type Asked } from './control.ts'
import { walk, watchPads } from './nav.ts'
import './player.css'

// TV mode (the server marks it on <html>) shows no computer keys: TV-MODE.md.
const onTv = () => document.documentElement.classList.contains('tv-mode')

/** A stream that is gone for good (the module says 404) isn't worth joining again. */
const verdict = (e: unknown): Verdict => ((e as { problem?: { status?: number } })?.problem?.status === 404 ? 'gone' : 'again')

// The player: a stream from a PC, in the page. It holds no game logic and knows no server: the
// page around it provides the module's routes through PlayerHost (host.ts). The stream arrives
// over ordinary WebRTC from the module's relay. WittyCouch and WittyRigs play with this one player.

export default function Player({ host, asked }: { host: PlayerHost; asked?: Asked }) {
  const video = useRef<HTMLVideoElement | null>(null)
  const pcRef = useRef<RTCPeerConnection | null>(null)
  const inputRef = useRef<RTCDataChannel | null>(null)
  const controlRef = useRef<RTCDataChannel | null>(null)
  const sidRef = useRef('')
  const padsRef = useRef<Pads | null>(null)
  const gone = useRef(false) // the page has left, though a start may still be on its way
  const reconRef = useRef<Reconnector | null>(null)
  const everUp = useRef(false) // the first connection of this stream was made
  const [phase, setPhase] = useState<'choose' | 'starting' | 'playing' | 'ended'>('choose')
  const [message, setMessage] = useState('')
  const [waiting, setWaiting] = useState<StartPhase>(null)
  const [link, setLink] = useState<Link>({ state: 'idle' })
  const [note, setNote] = useState('')
  const [menu, setMenu] = useState(false)
  // Every stream starts without sound: a click on the picture, or the button, turns it on.
  const [muted, setMuted] = useState(true)
  const [captured, setCaptured] = useState(false)
  const [padCount, setPadCount] = useState(0)
  const [poor, setPoor] = useState(false)
  const [touchPad, setTouchPad] = useState(() => matchMedia('(pointer: coarse)').matches)
  const [prefs, setPrefs] = useState<Prefs>(suitedPrefs)
  const [showStats, setShowStats] = useState(false)
  const [auto, setAuto] = useState(true)
  const [sample, setSample] = useState<Sample | null>(null)
  const [lowered, setLowered] = useState<Level | null>(null)
  const autoRef = useRef(true)
  const showRef = useRef(false)
  useEffect(() => { autoRef.current = auto; showRef.current = showStats }, [auto, showStats])
  // What the person chose is the best the stream may be; the levels below it are what quality steps through.
  const levels = useRef<Level[]>([])
  const quality = useRef<Quality>(startQuality())
  const counters = useRef<Counters | null>(null)
  // What the person chose before is the module's to keep (their own settings), read once the page is up.
  useEffect(() => {
    let live = true
    host.settings().then((v) => live && setPrefs((p) => choose(v, p)), () => {})
    return () => { live = false }
  }, [host])
  const touchState = useRef({ buttons: 0, lx: 0, ly: 0 })

  const send = useCallback((m: Uint8Array, reliable: boolean) => {
    const dc = reliable ? controlRef.current : inputRef.current
    if (dc?.readyState === 'open') dc.send(new Uint8Array(m))
  }, [])

  const hangUp = useCallback(() => {
    reconRef.current?.stop()
    reconRef.current = null
    padsRef.current?.stop()
    padsRef.current = null
    pcRef.current?.close()
    pcRef.current = null
    if (document.pointerLockElement) document.exitPointerLock()
    if (document.fullscreenElement) document.exitFullscreen().catch(() => {})
  }, [])

  /** The stream is over for this page: says why, and offers another go. */
  const finish = (why: string) => {
    const sid = sidRef.current
    hangUp()
    if (sid) void host.end(sid, false).catch(() => {})
    setLink({ state: 'idle' })
    setNote('')
    if (gone.current) return
    setMessage(why)
    setPhase('ended')
  }

  /** The size and rate asked of the PC: the width follows this screen's shape, on an even number, as encoders need. */
  const requestFor = (l: Level): StreamRequest => ({
    width: widthFor(l.height, window.screen?.width || 16, window.screen?.height || 9), height: l.height, fps: l.fps, bitrate: l.bitrate,
  })

  const begin = async () => {
    setPhase('starting')
    setWaiting(null)
    setMessage('')
    gone.current = false
    sidRef.current = ''
    void host.keep(toSettings(prefs)).catch(() => {})
    const chosen: Level = { height: prefs.height, fps: prefs.fps, bitrate: prefs.bitrate }
    levels.current = ladder(chosen)
    quality.current = startQuality()
    counters.current = null
    everUp.current = false
    setLowered(null)
    setSample(null)
    setLink({ state: 'idle' })
    // A PC that is asleep is woken and waited for: the module says which it is doing.
    const ask = window.setInterval(() => { host.starting().then((p) => { if (!gone.current) setWaiting(p) }, () => {}) }, 1500)
    let limit = 0
    let sid = ''
    try {
      const late = new Promise<never>((_, no) => { limit = window.setTimeout(() => no(new Error('The PC took too long to start the game. Try again.')), START_LIMIT) })
      const info = await Promise.race([host.start(requestFor(chosen)), late])
      sid = info.id
      sidRef.current = sid
      await connect(sid)
    } catch (e: any) {
      // Nothing can reach a stream with no page to show it, so it's ended here.
      if (!sid) void host.cancelStart().catch(() => {})
      if (gone.current) { hangUp(); if (sid) void host.end(sid, false).catch(() => {}); return }
      finish(e?.message || 'The stream couldn\'t start.')
    } finally {
      clearInterval(ask)
      clearTimeout(limit)
    }
  }

  /** Joins a stream: offers, takes the answer. Again for the same stream after a drop, as the game goes on. */
  const connect = async (sid: string) => {
    // Stopped when the page leaves mid-way: begin ends the stream.
    const stillHere = () => { if (gone.current) throw new Error('left') }
    stillHere()
    // Tracks from an earlier try have ended, and would leave the picture black.
    if (video.current) video.current.srcObject = null
    const old = pcRef.current
    pcRef.current = null
    old?.close()
    const pc = new RTCPeerConnection()
    pcRef.current = pc
    pc.addTransceiver('video', { direction: 'recvonly' })
    pc.addTransceiver('audio', { direction: 'recvonly' })
    controlRef.current = pc.createDataChannel('control')
    inputRef.current = pc.createDataChannel('input', { ordered: false, maxRetransmits: 0 })
    controlRef.current.onmessage = (e) => {
      if (typeof e.data !== 'string') return
      let m: any
      try { m = JSON.parse(e.data) } catch { return }
      if (m.type === 'rumble') padsRef.current?.rumble(m.controller, m.low, m.high)
      else if (m.type === 'status') setPoor(!!m.poor)
      else if (m.type === 'terminated') finish(END_REASONS[m.code] || `The stream ended (${m.code}).`)
    }
    pc.ontrack = (e) => {
      const v = video.current
      if (!v) return
      // Late is worse than rough, in a game: ask the browser to hold nothing back.
      const r = e.receiver as RTCRtpReceiver & { playoutDelayHint?: number; jitterBufferTarget?: number }
      try { r.playoutDelayHint = 0 } catch { /* not every browser has it */ }
      try { r.jitterBufferTarget = 0 } catch { /* not every browser has it */ }
      if (!v.srcObject) v.srcObject = new MediaStream()
      ;(v.srcObject as MediaStream).addTrack(e.track)
      v.play().catch(() => {
        // Browsers can refuse sound until someone touches the page.
        v.muted = true
        setMuted(true)
        v.play().catch(() => {})
      })
    }
    pc.onconnectionstatechange = () => {
      if (pcRef.current !== pc) return // an earlier connection, closed on purpose
      const s = pc.connectionState
      if (s === 'connected') {
        everUp.current = true
        counters.current = null
        setPhase('playing')
        setMessage('')
        setNote('')
        reconRef.current?.connected()
      } else if (s === 'disconnected') {
        reconRef.current?.disconnected()
      } else if (s === 'failed') {
        // Before the first picture it is a way that doesn't work. After it, it is a drop, and the game is still there.
        if (everUp.current) reconRef.current?.failed()
        else finish('The stream couldn\'t reach this device. If you\'re away from home, the server\'s UDP port may need opening: see the guide.')
      }
    }
    const offer = await pc.createOffer()
    await pc.setLocalDescription(offer)
    await new Promise<void>((done) => {
      if (pc.iceGatheringState === 'complete') return done()
      const t = window.setTimeout(done, 2000)
      pc.onicegatheringstatechange = () => { if (pc.iceGatheringState === 'complete') { clearTimeout(t); done() } }
    })
    stillHere()
    const answer = await host.answer(sid, pc.localDescription!.sdp)
    stillHere()
    await pc.setRemoteDescription({ type: 'answer', sdp: answer })
    stillHere()
    if (!padsRef.current) {
      const pads = new Pads(send, () => setMenu((m) => !m), setPadCount)
      padsRef.current = pads
      pads.start()
    }
    // From the first answer on, a drop is joined again, in view.
    if (!reconRef.current) {
      reconRef.current = new Reconnector(() => connect(sidRef.current), verdict, (l) => {
        setLink(l)
        if (l.state === 'lost') finish(l.message)
      })
    }
  }

  /** Starts the stream again at another level (the game keeps running on the PC), as the connection asks. */
  const restartAt = async (l: Level, why: string) => {
    setNote(why)
    setLowered(l === levels.current[0] ? null : l)
    reconRef.current?.stop()
    reconRef.current = null
    const old = pcRef.current
    pcRef.current = null
    old?.close()
    try {
      // The module ends the last stream of a person when another starts, and picks the game up where it is.
      const info = await host.start(requestFor(l))
      sidRef.current = info.id
      await connect(info.id)
    } catch (e: any) {
      if (!gone.current) finish(e?.message || 'The stream couldn\'t be restarted.')
    }
  }

  // What the connection is doing, about every second: for the overlay, and for the quality to follow.
  useEffect(() => {
    if (phase !== 'playing') return
    let busy = false
    const timer = window.setInterval(async () => {
      const pc = pcRef.current
      if (!pc || busy || pc.connectionState !== 'connected' || (!autoRef.current && !showRef.current)) return
      busy = true
      try {
        const { sample: s, counters: c } = readStats(await pc.getStats(), counters.current, performance.now())
        if (pcRef.current !== pc) return
        counters.current = c
        if (!s) return
        setSample(s)
        if (!autoRef.current || levels.current.length < 2) return
        const out = advance(quality.current, s, levels.current, levels.current[0].fps)
        quality.current = out.q
        if (out.change) {
          const l = levels.current[out.q.level]
          void restartAt(l, out.change === 'down' ? 'The connection is struggling: lowering the quality…' : 'The connection is steady: raising the quality…')
        }
      } catch { /* a connection that is closing has nothing to say */ } finally { busy = false }
    }, 1000)
    return () => clearInterval(timer)
  }, [phase])

  useEffect(() => {
    gone.current = false
    return () => { gone.current = true; hangUp() }
  }, [hangUp])
  // The menu is for the player: a controller's presses don't reach the game behind it, a held
  // on-screen button is let go, and the mouse comes back to point at the menu.
  useEffect(() => {
    padsRef.current?.setPaused(menu)
    if (!menu) return
    if (touchState.current.buttons || touchState.current.lx || touchState.current.ly) {
      touchState.current = { buttons: 0, lx: 0, ly: 0 }
      send(padMessage(0, 1, { buttons: 0, lt: 0, rt: 0, lx: 0, ly: 0, rx: 0, ry: 0 }), true)
    }
    if (document.pointerLockElement) document.exitPointerLock()
    setCaptured(false)
  }, [menu, send])

  const leave = async (quit: boolean) => {
    const sid = sidRef.current
    hangUp()
    if (sid) await host.end(sid, quit).catch(() => {})
    host.close()
  }

  /** The app's Stop: ends the stream, or the start on its way, and closes. The game stays running on the PC. */
  const stop = async () => {
    gone.current = true // a start still on its way ends what it gets
    const sid = sidRef.current
    hangUp()
    try {
      if (sid) await host.end(sid, false)
      else await host.cancelStart()
    } catch {
      gone.current = false
      setMessage('The stream couldn\'t be stopped.')
      setPhase('ended')
      return false
    }
    window.setTimeout(() => host.close(), 0) // after the answer has gone
    return true
  }
  const cancel = () => { gone.current = true; void host.cancelStart().catch(() => {}).finally(() => leave(false)) }
  const acts = { begin: () => void begin(), stop, menu: () => setMenu((m) => !m), cancel }
  // What the app's own controls do, for as long as the player is on the page.
  useEffect(() => {
    if (!asked) return
    asked.current = (action) => control(action, phase, acts)
    return () => { asked.current = null }
  })

  useEffect(() => { asked?.controls?.(takes(phase)) }, [asked, phase])

  // Back, however it is pressed: one level up, and out of the view only where nothing is running.
  const back = () => control('back', phase, acts) === true
  // A panel is showing: a remote, the arrow keys and a controller move through it.
  const panel = phase !== 'playing' || menu
  const latest = useRef(back)
  latest.current = back
  // The app's Back (its bar, the browser's, a phone's, a remote's) asks the player first.
  useEffect(() => {
    if (!asked) return
    asked.back = () => latest.current()
    return () => { asked.back = null }
  }, [asked])
  useEffect(() => {
    const keys = (e: KeyboardEvent) => {
      // While the game has the keyboard, every key is the game's.
      if (e.defaultPrevented || (captured && !menu && phase === 'playing')) return
      if (isBack(e.key) || (onTv() && e.key === 'Backspace')) {
        e.preventDefault()
        if (!e.repeat && !latest.current()) host.close()
      } else if (panel && e.key.startsWith('Arrow')) {
        const step = e.key.slice(5).toLowerCase() as 'up' | 'down' | 'left' | 'right'
        // A choice and a slider use left and right themselves.
        if ((step === 'left' || step === 'right') && !(e.target instanceof HTMLButtonElement)) return
        if (walk(step)) e.preventDefault()
      }
    }
    window.addEventListener('keydown', keys)
    return () => window.removeEventListener('keydown', keys)
  }, [captured, menu, panel, phase, host])
  useEffect(() => {
    if (!panel) return
    return watchPads((s) => { if (s !== 'back') walk(s); else if (!latest.current()) host.close() })
  }, [panel, host])

  // Keyboard and mouse, once the picture has been clicked. Everything goes to the PC until
  // the way out below: browsers won't let a page hold on to Esc without the keyboard lock.
  useEffect(() => {
    if (phase !== 'playing') return
    const held = new Set<string>()
    // Anything held down when the keyboard stops going to the PC stays down there unless it's let go.
    const release = () => {
      held.forEach((code) => { const m = keyMessage(code, false, { shiftKey: false, ctrlKey: false, altKey: false, metaKey: false }); if (m) send(m, true) })
      held.clear()
    }
    const key = (down: boolean) => (e: KeyboardEvent) => {
      if (e.ctrlKey && e.altKey && e.shiftKey && e.code === 'KeyM') {
        e.preventDefault()
        if (down) setMenu((m) => !m)
        return
      }
      if (e.ctrlKey && e.altKey && e.shiftKey && e.code === 'KeyS') {
        e.preventDefault()
        if (down) setShowStats((v) => !v)
        return
      }
      if (menu || !captured) return
      if (vkFor(e.code) === undefined) return
      e.preventDefault()
      if (down && e.repeat) return
      if (down) held.add(e.code)
      else held.delete(e.code)
      const m = keyMessage(e.code, down, e)
      if (m) send(m, true)
    }
    const onDown = key(true), onUp = key(false)
    const lock = () => {
      const locked = document.pointerLockElement === video.current || !!document.fullscreenElement
      if (!locked && captured) {
        release()
        setCaptured(false)
      }
    }
    window.addEventListener('keydown', onDown)
    window.addEventListener('keyup', onUp)
    document.addEventListener('pointerlockchange', lock)
    document.addEventListener('fullscreenchange', lock)
    return () => {
      document.removeEventListener('fullscreenchange', lock)
      window.removeEventListener('keydown', onDown)
      window.removeEventListener('keyup', onUp)
      document.removeEventListener('pointerlockchange', lock)
      release()
    }
  }, [phase, menu, captured, send])

  const capture = async () => {
    const v = video.current
    if (!v || menu) return
    if (muted) { v.muted = false; setMuted(false) }
    try { await (v.parentElement as HTMLElement).requestFullscreen?.() } catch { /* a phone or a frame may refuse */ }
    try {
      await (navigator as Navigator & { keyboard?: { lock?(): Promise<void> } }).keyboard?.lock?.()
    } catch { /* only some browsers, and only when fullscreen */ }
    // Some browsers and most phones won't lock the pointer. The keyboard still comes along, and
    // the mouse then moves by where it is rather than how far it went.
    try { await (v.requestPointerLock() as unknown as Promise<void> | undefined) } catch { /* see above */ }
    setCaptured(true)
  }

  const mousePosition = (e: ReactPointerEvent<HTMLVideoElement>) => {
    const v = e.currentTarget
    const r = v.getBoundingClientRect()
    // The picture fills the element's shorter side, with bars on the other.
    const scale = Math.min(r.width / (v.videoWidth || r.width), r.height / (v.videoHeight || r.height))
    const w = (v.videoWidth || r.width) * scale, h = (v.videoHeight || r.height) * scale
    const x = e.clientX - r.left - (r.width - w) / 2, y = e.clientY - r.top - (r.height - h) / 2
    return positionMessage(Math.max(0, Math.min(w, x)), Math.max(0, Math.min(h, y)), w, h)
  }
  const onMove = (e: ReactPointerEvent<HTMLVideoElement>) => {
    if (document.pointerLockElement === e.currentTarget) send(moveMessage(e.movementX, e.movementY), false)
    else if (e.pointerType === 'touch' || captured) send(mousePosition(e), false)
  }
  const onPress = (e: ReactPointerEvent<HTMLVideoElement>, down: boolean) => {
    if (menu) return
    if (e.pointerType === 'mouse' && !captured) {
      if (down) void capture()
      return
    }
    if (e.pointerType === 'touch' && down) send(mousePosition(e), true)
    send(buttonMessage(e.button, down), true)
    e.preventDefault()
  }

  // The on-screen controller.
  const sendTouch = useCallback(() => {
    const t = touchState.current
    send(padMessage(0, 1, { buttons: t.buttons, lt: 0, rt: 0, lx: t.lx, ly: t.ly, rx: 0, ry: 0 }), true)
  }, [send])
  const press = (flag: number, down: boolean) => {
    touchState.current.buttons = down ? touchState.current.buttons | flag : touchState.current.buttons & ~flag
    sendTouch()
    if (down) navigator.vibrate?.(8)
  }
  const stickRef = useRef<HTMLDivElement | null>(null)
  const onStick = (e: ReactPointerEvent<HTMLDivElement>, end = false) => {
    const el = stickRef.current
    if (!el) return
    if (end) {
      touchState.current.lx = touchState.current.ly = 0
    } else {
      const r = el.getBoundingClientRect()
      const clamp = (v: number) => Math.max(-1, Math.min(1, v))
      touchState.current.lx = Math.round(clamp((e.clientX - r.left - r.width / 2) / (r.width / 2)) * 32767)
      touchState.current.ly = Math.round(clamp(-(e.clientY - r.top - r.height / 2) / (r.height / 2)) * 32767)
    }
    sendTouch()
  }
  const touchButton = (label: string, flag: number, cls: string) => (
    <button key={label} type="button" className={'ml-t ' + cls} aria-label={label}
      onPointerDown={(e) => { e.preventDefault(); press(flag, true) }} onPointerUp={() => press(flag, false)} onPointerCancel={() => press(flag, false)} onPointerLeave={() => press(flag, false)}>{label}</button>
  )
  const T = TOUCH_BUTTONS

  const setHeight = (height: number) => setPrefs((p) => ({ ...p, height, bitrate: defaultBitrate(height, p.fps) }))
  const setFps = (fps: number) => setPrefs((p) => ({ ...p, fps, bitrate: defaultBitrate(p.height, fps) }))

  return (
    // "wp-playing" stands the app's TV-style controller and arrow navigation down, as WittyPlay's player
    // does, and only while there's a game to send them to: a remote still has to reach these panels.
    <div className={'ml-root' + (phase === 'playing' && !menu ? ' wp-playing' : '')}>
      <video ref={video} className="ml-video" autoPlay playsInline muted={muted} disablePictureInPicture
        onPointerMove={onMove} onPointerDown={(e) => onPress(e, true)} onPointerUp={(e) => onPress(e, false)} onContextMenu={(e) => e.preventDefault()}
        onWheel={(e) => { if (captured) send(scrollMessage(-e.deltaY, false), true); if (captured && e.deltaX) send(scrollMessage(e.deltaX, true), true) }} />

      {phase === 'choose' && (
        <div className="ml-panel" role="dialog" aria-label={`Play ${host.title}`}>
          <h1>{host.title}</h1>
          <label>Picture
            <select value={prefs.height} onChange={(e) => setHeight(+e.target.value)}>
              {HEIGHTS.map((h) => <option key={h} value={h}>{h === 2160 ? '4K' : `${h}p`}</option>)}
            </select>
          </label>
          <label>Frames a second
            <select value={prefs.fps} onChange={(e) => setFps(+e.target.value)}>
              {[30, 60, 90, 120].map((f) => <option key={f} value={f}>{f}</option>)}
            </select>
          </label>
          <label>Quality: {(prefs.bitrate / 1000).toFixed(0)} Mbps
            <input type="range" min={2000} max={150000} step={1000} value={prefs.bitrate} onChange={(e) => setPrefs({ ...prefs, bitrate: +e.target.value })} />
            <small>Lower it if the picture stutters on Wi-Fi or away from home.</small>
          </label>
          <div className="ml-row">
            <button className="ml-btn primary" autoFocus onClick={begin}>Play</button>
            <button className="ml-btn" onClick={() => host.close()}>Back</button>
          </div>
        </div>
      )}
      {/* Starting can take up to two minutes (the PC waking a game): a way back, by keyboard and remote too. */}
      {phase === 'starting' && (
        <div className="ml-panel" role="status">
          <p>{waiting === 'waking' ? 'Waking the PC…' : 'Starting…'}</p>
          <p className="ml-note">{waiting === 'waking' ? 'It was asleep. This usually takes under a minute.' : 'The game is starting on the PC. This can take a little while.'}</p>
          <div className="ml-row"><button className="ml-btn" autoFocus onClick={cancel}>Cancel</button></div>
        </div>
      )}
      {phase === 'ended' && (
        <div className="ml-panel" role="alert">
          <p>{message}</p>
          <div className="ml-row">
            <button className="ml-btn primary" autoFocus onClick={() => { setMessage(''); setPhase('choose') }}>Try again</button>
            <button className="ml-btn" onClick={() => host.close()}>Back</button>
          </div>
        </div>
      )}

      {phase === 'playing' && !captured && !menu && !touchPad && (
        <div className="ml-hint">{!onTv() && <>Click the picture for keyboard and mouse. <kbd>Esc</kbd> gives them back. </>}{padCount > 0 ? `${padCount} controller${padCount > 1 ? 's' : ''} connected.` : 'A controller works as soon as you press a button on it.'}</div>
      )}
      {phase === 'playing' && link.state === 'reconnecting' && (
        <div className="ml-poor ml-banner" role="status">
          <span>The connection dropped. Joining the game again (try {link.attempt} of {link.of})…</span>
          <button className="ml-btn" onClick={() => leave(false)}>Leave</button>
        </div>
      )}
      {phase === 'playing' && link.state !== 'reconnecting' && note && <div className="ml-poor" role="status">{note}</div>}
      {poor && phase === 'playing' && link.state !== 'reconnecting' && !note && <div className="ml-poor" role="status">{auto ? 'The connection is struggling.' : 'The connection is struggling. Lower the quality if this keeps up.'}</div>}
      {phase === 'playing' && showStats && (
        <div className="ml-stats" role="group" aria-label="Connection statistics">
          {sample ? describe(sample).map((t, i) => <span key={i}>{t}</span>) : <span>Measuring…</span>}
          {lowered && <span>Lowered to {lowered.height}p, {(lowered.bitrate / 1000).toFixed(0)} Mbps</span>}
        </div>
      )}
      {phase === 'playing' && !captured && <button className="ml-menu-btn" onClick={() => setMenu(!menu)} aria-expanded={menu}>Menu</button>}
      {phase === 'playing' && !captured && !menu && muted && <button className="ml-menu-btn ml-sound" onClick={() => setMuted(false)}>Turn sound on</button>}

      {phase === 'playing' && touchPad && !menu && (
        <div className="ml-touch">
          <div className="ml-t-left">
            {touchButton('LB', T.lb, 'sh')}
            <div className="ml-stick" ref={stickRef} onPointerDown={(e) => { e.currentTarget.setPointerCapture(e.pointerId); onStick(e) }} onPointerMove={(e) => { if (e.buttons || e.pointerType === 'touch') onStick(e) }} onPointerUp={(e) => onStick(e, true)} onPointerCancel={(e) => onStick(e, true)} role="presentation" />
            <div className="ml-dpad">{touchButton('↑', T.up, 'u')}{touchButton('←', T.left, 'l')}{touchButton('→', T.right, 'r')}{touchButton('↓', T.down, 'd')}</div>
          </div>
          <div className="ml-t-mid">{touchButton('Back', T.back, 'sm')}{touchButton('Start', T.start, 'sm')}</div>
          <div className="ml-t-right">
            {touchButton('RB', T.rb, 'sh')}
            <div className="ml-abxy">{touchButton('Y', T.y, 'u')}{touchButton('X', T.x, 'l')}{touchButton('B', T.b, 'r')}{touchButton('A', T.a, 'd')}</div>
          </div>
        </div>
      )}

      {menu && phase === 'playing' && (
        <div className="ml-panel" role="dialog" aria-label="Game menu">
          <h1>{host.title}</h1>
          <p className="ml-note">{onTv() ? 'Back, or holding Start, Back and both shoulders, opens this.' : <>Press <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd>, or hold Start, Back and both shoulders, to open this.</>}</p>
          <button className="ml-btn primary" autoFocus onClick={() => setMenu(false)}>Back to the game</button>
          <button className="ml-btn" onClick={() => setMuted(!muted)}>{muted ? 'Turn sound on' : 'Turn sound off'}</button>
          <button className="ml-btn" aria-pressed={showStats} onClick={() => setShowStats(!showStats)}>{showStats ? 'Hide' : 'Show'} the connection stats</button>
          <button className="ml-btn" aria-pressed={auto} onClick={() => setAuto(!auto)}>Automatic quality: {auto ? 'on' : 'off'}</button>
          <button className="ml-btn" onClick={() => { setTouchPad(!touchPad); setMenu(false) }}>{touchPad ? 'Hide' : 'Show'} the on-screen controller</button>
          <button className="ml-btn" onClick={() => leave(false)}>Leave it running on the PC</button>
          <button className="ml-btn danger" onClick={() => leave(true)}>Close the game</button>
        </div>
      )}
    </div>
  )
}
