# WittyCouch

Plays the games on any PC running Sunshine, in your browser, through WittyMediaServer. You need it if you, or a friend, have a gaming PC with Sunshine on it.

It's a module of [WittyMediaServer](https://github.com/wittywilla/WittyMediaServer) ([wittymediaserver.com](https://wittymediaserver.com)). To make a PC's games a library that everyone on the server can be given, use [WittyRigs](https://github.com/wittywilla/WittyRigs), which is built on this.

It isn't part of, or made by, the Moonlight or Sunshine projects.

<!-- pictures -->

![The Game PCs page](docs/images/couch-page.webp)

<sub>Game PCs in WittyMediaServer, on a server with none added yet.</sub>

![The Game PCs page in Settings](docs/images/settings-couch.webp)

<sub>Settings, Game PCs, on a server with none added yet.</sub>

<!-- /pictures -->

## What it does

- **Finds PCs** and pairs with them using a PIN, with the PC's certificate pinned.
- **Lists a PC's games,** and starts, resumes and quits them. It can wake a PC.
- **Plays them in the page** with controllers, keyboard, mouse and touch. Frames travel over WebRTC and aren't decoded or re-encoded on the server.
- **Points to the separately installed Moonlight app** on a device that can't play in a page.

The stream library, WittyCouch Host, is linked into the module: there is nothing else to install on the server. It connects to a PC someone else may run, and what that PC offers isn't provided or checked. No games come with it.

How to use it is in **Help** inside WittyMediaServer: see Game PCs.

It owns the whole feature (module API 6): its routes at `/api/v2/modules/wittycouch/…`, each person's PCs in its own database, their keys and the PCs' pictures in its own folder, its settings, the Game PCs screens in the web app, and SDUI pages (`wittycouch`, `wittycouch-host`) that every other app draws, the Apple TV and Android TV apps among them.

## How to get it

An admin adds it from the module store inside WittyMediaServer: **Settings → Module store**, then **Browse**, then **Install** on WittyCouch. This version carries module API 6 (`integration.json`: its routes, screens and data) and is for 0.9 servers. The range it fits is in `module.json`: 0.9.0-alpha through 0.9.x. Servers 0.8.x keep the 0.4.x line.

Adding it brings WittyCouch Host, which it's built on.

## What it needs

- [WittyCouch Host](https://github.com/wittywilla/WittyCouchHost), which carries the stream.
- A PC running Sunshine, which you set up yourself.
- It asks the server for three permissions: network, running programs, and data.

It's built on pion/webrtc and [WittyModule](https://github.com/wittywilla/WittyModule), built in. It's written in Go with no cgo, and the player in `web/` is React.

## Platforms

A real browser, Edge on Windows, has played a real stream from a real Sunshine. Real games on real gaming PCs haven't been tried yet.

A program is built for each system below, and the server uses the right one.

| System | Where it stands |
|---|---|
| Linux (x64, arm64, 32-bit ARM, x86) | Its tests pass on x64, and it installs on a test server with its host. The other CPUs are only built |
| Windows (x64, arm64) | Built. This version hasn't been run on Windows since it became its own program |
| macOS (Intel, Apple silicon) | Built by the release tool. It has not been run on a real Mac |
| FreeBSD (amd64, arm64) | Cross-compiled only. It has not been run |

On macOS and FreeBSD the server has no sandbox for a module's helper: it gets a small environment and a soft memory limit, and nothing more.

WittyCouch Host has no FreeBSD build, so on FreeBSD the store says so in place of **Install**. It also has none for 32-bit Linux or Windows on arm64.

## Building and testing

You need Rust (`rustup`) and Node.js 22, as CI uses, and `witty` from WittyModule.

```bash
cargo build --release -p wittycouch
```

```bash
npm install && npm test
```

```bash
cargo test --workspace
```

```bash
witty check --strict
```

`npm test` builds the two views (esbuild, into `web/dist`) and runs their tests; `witty check` needs them built. The Rust tests run against a stand-in for Sunshine and real WebRTC with a stand-in for the host program. To test against a real Sunshine:

```bash
WITTYCOUCH_REAL=127.0.0.1 WITTYCOUCH_USER=name WITTYCOUCH_PASS=secret cargo test --test real -- --ignored
```

| Part | What for |
|---|---|
| `crates/wittycouch-gamestream` | A PC's client API: finding, pairing, its games, starting and ending one, waking it, and the rules on which addresses may be reached |
| `crates/wittycouch` | The module: its routes, sources and commands, each person's PCs, and the relay that carries WittyCouch Host's frames to a browser over WebRTC and input back |
| `web` | The player and the page to add a PC |

How each 0.9 behaviour was carried over, and what is not proven, is in [docs/RUST-PORT.md](docs/RUST-PORT.md).

## Licence

GNU Affero General Public License v3.0 (or later): see [LICENSE](LICENSE) and [NOTICE](NOTICE). If you redistribute it or build on it, please keep the NOTICE attribution. It contains no Moonlight or Sunshine code. Each package carries the licences of the libraries it is built with.

To stream, it starts WittyCouch Host, a separate program under the AGPL-3.0-or-later with Moonlight-derived parts under the GPL-3.0, built on [moonlight-common-c](https://github.com/moonlight-stream/moonlight-common-c). The two only exchange the messages in that program's `PROTOCOL.md`, over pipes. Moonlight and Sunshine are GPL-3.0 programs. Each release archive carries a `THIRD-PARTY-NOTICES.txt` for what its programs link.

<!-- witty -->
## Releases

A `v<version>` tag that matches `witty.json` builds the packages, signs them and publishes a release
(`.github/workflows/release.yml`). The *withdraw* workflow on the *Actions* tab takes a version back.
<!-- /witty -->

## Legal

WittyCouch is an independent open-source project. It isn't associated with, sponsored by or endorsed by
the Moonlight or Sunshine projects, NVIDIA, or any game publisher. It connects to a PC someone else may
run, and what that PC offers isn't provided or checked by this project. No games come with it. Any
third-party names here only describe what it works with, and belong to their owners. It's provided
“as is”, with no warranty; see [LICENSE](LICENSE). Local law applies to how you use it. This isn't legal
advice.
