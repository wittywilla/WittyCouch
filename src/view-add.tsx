// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
// The view "add" (views.add in witty.json): adding a PC by its address, finding PCs, installing what a
// PC needs and the ways to play, on the Game streaming page. Apps with no module views show the lists alone.
import { createRoot } from 'react-dom/client'
import AddPc from './AddPc.tsx'
import { applyTheme } from './host.ts'
import { applyPage } from '../web/player/host.ts'
import { connect } from '../web/player/witty.js'

const root = createRoot(document.getElementById('root') as HTMLElement)

async function main() {
  const witty = await connect()
  applyPage(witty.hello)
  applyTheme(witty.hello.theme)
  witty.on('theme.changed', applyTheme)
  root.render(<AddPc bridge={witty} />)
}

main().catch((e) => {
  root.render(<p role="alert" className="ca-error">{e instanceof Error ? e.message : 'Something went wrong.'}</p>)
})
