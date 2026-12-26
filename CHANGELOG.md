# Changelog

What changed in WittyCouch, newest first. What changed before it had a repository of its own is in the
[WittyMediaServer changelog](https://github.com/wittywilla/WittyMediaServer/blob/master/CHANGELOG.md).

## Unreleased

- **Game streaming shows your PCs, and one page adds one**: the search of the network and the address were on both pages, and twice on one. The administrator's settings are in Settings > Modules alone, in groups and in plain words, with Automatic for the picture's size and rate.
### What's new

- **Back no longer drops you out of a game.** The app's Back, a remote's Back and Esc open the game menu, and close it again. While a game is starting, they cancel the start.
- **The game menu works with a controller and a remote.** The d-pad or stick moves, A chooses, B goes back. Opening the menu frees the mouse, and nothing pressed in the menu reaches the game.
- **The pages follow the look.** Buttons have the look's corner (they were drawn square), and light and dark follow it.
- **The page and its menu entry are called "Game streaming"**, so they aren't mistaken for the server's Game PCs, and an empty list offers **Add a PC**.
- **The page shows at once.** Looking on the network and asking each PC how it is go on by themselves, and the page fills in as they answer.
- **A stream starts muted.** **Turn sound on** is on the picture and in the game menu; clicking the picture turns it on too.
- **A settings page of its own.** Administrators open **Settings** on the Game PCs page; each setting is saved as it is changed.
- **The desktop is behind a switch.** A PC's games list has **Show the desktop too**, off until turned on and remembered for each person. A desktop that is running is listed either way.
- **Play wakes a sleeping PC.** Playing on a PC that doesn't answer sends the wake-up signal, shows "Waking the PC…" and then "Starting…", waits up to two minutes and starts the game, with Cancel. Before, it said the PC might be asleep.
- **A dropped connection joins the game again by itself.** The player tries the same stream again after 0.5, 1, 2, 4 and 8 seconds, shows each try, and then says clearly that it gave up and offers Try again.
- **Connection stats, and quality that follows the connection.** The game menu (or Ctrl+Alt+Shift+S) shows the picture size, frames a second, bitrate, round trip and packets lost. When packets keep getting lost or frames come late, the bitrate and then the picture size step down; when it is steady again they step back up, never above what the person chose. The menu turns it off.

### Changed

- **On WittyModule `sdk/witty-0.10` 0e5b989.**
- **One player for WittyCouch and WittyRigs.** The player and the session code are in `web/player`, which WittyRigs builds from this repository at a pinned commit instead of keeping a copy.
- **On WittyModule `sdk/witty-0.10` 3d84495.** Page commands answer with the SDK's typed `Answer` (`Answer::refresh()`, `Answer::errors(..)`) instead of a hand-built JSON map.
- New routes `GET /start` and `DELETE /start`: what a game on its way is waiting for, and giving it up.

## 0.6.0

### Changed

- **On WittyModule `sdk/witty-0.10` 3c0665c (SDUI phase 1).** The page commands are `wittycouch:<name>` (`wittycouch:host.add`) and every one is a `uiCommand` that answers 200 with an SDUI Answer: `refresh` where it used to say nothing, and an address that can't be used in `errors` so the form stays open. The server's module routes are at `/api/v2/modules/wittycouch/…`.
- **The stream's UDP port is granted, not a setting.** WittyCouch asks for one UDP port in its manifest (46800), the server gives it (an administrator may move it) and every stream shares it. The `udpPort` setting is gone.
- **No UDP grant means no playing in the page.** With no UDP port granted, no socket is bound, the games' rows keep only the other ways to play, and starting one in the page is refused with a reason (`udp-not-granted`) instead of binding any free port.

### What's new

- **Written again in Rust, for module API 7.** One small program per server, started when someone needs it and stopped when they don't. It links the stream library instead of running it as a second program, and sends the stream to the browser itself. Everything 0.5 did is still there.
- **The player and the Add a PC page are module views** (`play`, `add`), drawn inside every app that can show them. The list of PCs and each PC's page are screens every app draws.

## 0.5.0

### What's new

- **Made for WittyMediaServer 0.9.** Module API 6, built with WittyModule 0.6.0, for servers 0.9.0-alpha to 0.9.x. Servers 0.8.x keep the 0.4.x line.

## 0.4.4

- **Updated dependencies:** esbuild from 0.27.7 to 0.28.2; github.com/pion/ice/v4 from 4.4.8 to 4.4.9.

## 0.4.3

- **A television says what its remote and controller can do.** In TV mode the game screen no longer tells you to click the picture or press Esc, and the game menu says to hold Start, Back and both shoulders, without the computer's key combination.

## Developer notes for 0.4.3

- `onTv()` (the server's `html.tv-mode`) gates the keyboard and mouse hint and the menu's key combination in `web/Player.tsx` (docs/TV-MODE.md).
- `scripts/test-web.mjs` imports the built bundle by file URL, so `npm test` also runs on Windows.

## 0.4.2

- The README's pictures are retaken from WittyMediaServer 0.8.0-alpha.

## 0.4.1

- The first published release on module API 5, with the WittyModule 0.5.4 workflows. The tag v0.4.0 was made with workflows that couldn't build it and was never published.

## 0.4.0

- **Module API 5 (0.4.0):** WittyCouch owns the whole Game PCs feature, and the server has none of it. Its routes are its own, at `/api/v2/modules/wittycouch/…` (`/status`, `/find`, `/hosts`, `/hosts/{id}` and its `pair`, `apps`, `wake`, `quit`, `/sessions/{sid}`), checked again in its service. Each person's PCs are in its own database, starting empty: nothing is brought over from a server's. Who may use it and where it may connect are its own settings (`access`, `private`, `internet`, `customPorts`, `maxStreams`, `udpPort`, `publicIp`, `stun`). The server says where WittyCouch Host is, and an account that goes takes its PCs, key and pictures with it.
- Game PCs, one PC's page, the player and Settings, Game PCs are its web part's, and every app draws its SDUI pages (`wittycouch`, `wittycouch-host`): a person's PCs, those found on the network to add with a press, waking, pairing with the PIN shown, ending what's running, removing, and each PC's games. On a TV a game is played in a streaming app.
- The server no longer calls it by facade: `rpc` and `facade.json` are gone. `relay` can run the host program with a launcher's arguments before its own (`Options.Args`, `StartHostWith`, `CheckProgramWith`).
- Built on WittyModule 0.5.4 and module API 5, with its web builder (its workflows use WittyModule 0.5.4); the module's own copy of `build-bundle.mjs` is gone.

- **Module API 4:** carries `sdui.json`, its theme scope (the games accent), and needs WittyMediaServer 0.8.0-alpha or later. It adds no pages of its own: its screens are the server's.
- What a PC reports about itself (its versions, its stream address) can no longer add settings of its own to what WittyCouch Host is told: line breaks and NULs in those values are dropped.
- Fits servers up to 0.8.x, so WittyMediaServer 0.8.0-alpha accepts it; it was limited to 0.6.x.
- A host program of protocol 10 or 12 is no longer taken for one of protocol 1: the version check reads the number exactly.
- The steps for pairing a device name the page as it's called now: Settings, Game PCs.
- WittyCouch is now a service of its own, with nothing compiled into a server: `wittycouch-module` talks to the computers games run on and holds the streams from them.
- WittyCouch is now a project of its own, developed and released from this repository.
