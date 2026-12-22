// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
import { useEffect, useRef, useState } from 'react'
import { OPS, type Bridge } from './host.ts'
import { detect, installFor } from './plan.ts'
import { addressOf, WAYS_TO_PLAY, type Added, type Found } from './found.ts'
import './add.css'

type Host = Bridge & { navigate?: (to: string) => Promise<unknown>; notify?: (t: string, tone?: string) => Promise<unknown>; resize?: (h: number) => Promise<unknown> }

export default function AddPc({ bridge }: { bridge: Host }) {
  const [address, setAddress] = useState('')
  const [busy, setBusy] = useState(false)
  const [finding, setFinding] = useState(false)
  const [found, setFound] = useState<Found[] | null>(null)
  const [error, setError] = useState('')
  const box = useRef<HTMLDivElement | null>(null)
  const install = installFor(detect(navigator.userAgent, navigator.maxTouchPoints).os)

  // The page around this one is told how tall it is, as it changes.
  useEffect(() => {
    const el = box.current
    if (!el || !bridge.resize) return
    const ro = new ResizeObserver(() => void bridge.resize?.(el.offsetHeight + 8).catch(() => {}))
    ro.observe(el)
    return () => ro.disconnect()
  }, [bridge])

  const add = async (addr: string) => {
    setBusy(true)
    setError('')
    try {
      const h = (await bridge.call(OPS.add, { body: { address: addr } })) as Added
      setAddress('')
      setFound(null)
      void bridge.notify?.(`${h.name} was added. Pair it next.`)
      void bridge.navigate?.(`/page/wittycouch-host?item=${h.id}&name=${encodeURIComponent(h.name)}`)
    } catch (e) {
      setError(e instanceof Error ? e.message : "That PC couldn't be added.")
    } finally {
      setBusy(false)
    }
  }
  const find = async () => {
    setFinding(true)
    setError('')
    try {
      setFound((await bridge.call(OPS.find)) as Found[])
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Looking failed.')
    } finally {
      setFinding(false)
    }
  }

  return (
    <div className="ca-root" ref={box}>
      <section aria-label="Add a PC">
        <h2>Add a PC by its address</h2>
        <form onSubmit={(e) => { e.preventDefault(); if (address.trim()) void add(address.trim()) }}>
          <label>
            Its address
            <input value={address} onChange={(e) => setAddress(e.target.value)} placeholder="192.168.1.20 or a friend's address" autoCapitalize="off" autoCorrect="off" spellCheck={false} maxLength={300} />
          </label>
          <button disabled={busy || !address.trim()} aria-busy={busy}>{busy ? 'Checking…' : 'Add'}</button>
        </form>
        <p><button type="button" onClick={find} disabled={finding} aria-busy={finding}>{finding ? 'Looking…' : 'Find PCs on the network'}</button></p>
        {found && (found.length === 0
          ? <p className="ca-note">None answered. Type its address instead.</p>
          : <ul>{found.map((f) => (
            <li key={addressOf(f)}><span><b>{f.name}</b> <span className="ca-note">{f.address}</span></span>
              {f.added ? <span className="ca-note">Already added</span> : <button type="button" disabled={busy} onClick={() => void add(addressOf(f))}>Add</button>}</li>
          ))}</ul>)}
        {error && <p role="alert" className="ca-error">{error}</p>}
      </section>
      <details>
        <summary>The PC needs Sunshine</summary>
        <p>Sunshine is a free program that shares a PC's games. Whoever owns the PC installs it from <a href="https://github.com/LizardByte/Sunshine/releases/latest" target="_blank" rel="noreferrer noopener">its own releases page</a>, and sets a user name and password at <code>https://localhost:47990</code> on that PC.</p>
        <p className="ca-note">Connecting to a PC over the internet needs its owner to have opened its ports, which puts it on the internet: a private network such as Tailscale is safer.</p>
      </details>
      <details>
        <summary>Ways to play</summary>
        <ul>{WAYS_TO_PLAY.map((w) => <li key={w.who}><b>{w.who}.</b> {w.how}</li>)}</ul>
        {install && (
          <p>On this device, Moonlight is another way to play: <a href={install.url} target="_blank" rel="noreferrer noopener">{install.name}</a> ({install.license}, <a href={install.source} target="_blank" rel="noreferrer noopener">source</a>). {install.note}</p>
        )}
      </details>
    </div>
  )
}
