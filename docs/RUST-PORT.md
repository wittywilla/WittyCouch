# The module layer in Rust (module API 7)

The control client is `crates/wittycouch-gamestream` (see RUST-PORT-GAMESTREAM.md). The module is `crates/wittycouch` (binary `wittycouch`), the pages are `src/` (built by `scripts/build.mjs`), and the files of the module are `witty.json`, `api.json`, `settings.json` and `screens.json`. There are no `.go` files left.

## How it is put together

- **One process, on demand** (`run: on-demand`, `idleStop: 2m`), on a current-thread runtime. `busy` is true while any stream or pairing runs, so the server never stops it under a game.
- **The stream library is linked** (`wittycouch_host`, git dependency): no second program, so `/status` says `ready: true` always and the "needs a program" paths of 0.9 (`no-sunshine` state from a missing program, the admin note) do not exist. A PC that does not answer as a game-stream server is still `error`.
- **The browser leg is `str0m`** (sans-IO WebRTC, pure Rust crypto, no C). H.264 and Opus pass through untouched. `relay/rtc.rs` runs one viewer; `relay/net.rs` owns the UDP socket(s); `relay/mod.rs` joins a viewer to the library's events; `relay/input.rs` checks what the page's data channel sends before it reaches the PC.
- **Data** is in the module's data folder: `pcs.json` (a small JSON file, written whole through a temporary file and a rename), `identities/<a digest of their id>/` (the person's certificate and key) and `art/`. No SQLite, no database crate: one file for at most 32 PCs a person is lighter than an engine, and idle costs nothing.
- **Pages:** the player is the view `play` (`fullscreen`, `pointer-lock`, `gamepad`, `autoplay`); the page that adds a PC and says how to install and how to play is the view `add`. The list, each PC and the list of games are screens (sources `hosts`, `found`, `host`, `apps`; commands `host.add`, `wake`, `quit`, `pair`, `pairCancel`, `remove` calling the routes by operationId). An app that cannot show module views shows the lists alone (`fallback: false`).

## Decisions

| Decision | Why |
|---|---|
| CouchHost as a library, not a child program | One process, no pipe protocol to keep, no second install, no per-session process start. The 0.9 start-values-on-one-line and check-program tests have nothing left to test. |
| `str0m` | Pure Rust, sans-IO (the module owns the sockets and the clock), small, and rust-crypto needs no C. A page's offer is answered with H.264 and Opus only. |
| JSON file store | Low-end hardware is a major priority. Reads are in memory; writes are rare. |
| UDP port | `witty.json` asks `network.listen.lan` for one UDP port (46800), with a reason. `settings_of` reads it from `GET /v1/grants` with the SDK's `Grants::port("network.listen.lan", Udp)`, an `Option<u16>` (an administrator may have moved the port). `Some(p)` is UDP on `p`. `None` (no grant, a refused one, another capability, or TCP only) means games can't play in the page: no UDP socket is bound, the games' rows leave out "play in the page" and keep the other ways (the PC's client app), a direct start answers a 409 problem with code `udp-not-granted`, and the module logs once under its `streams` log topic. The server enforces port grants deny-by-default, so there is no any-free-port fallback; only a test asks for port 0, explicitly. There is no `udpPort` setting. |
| Candidates | Every private IPv4 interface address, the `publicIp` setting if set (added as well as, not instead of, the interface addresses), and a STUN-learned address for each `stun` server. A fixed port is shared by every stream through one socket that tells streams apart by the ICE user name. |
| One stream a person; `maxStreams` in all | As 0.9: a new start ends the old one only once it is allowed to go ahead. Streams end on stop, on `user.deleted`, when the PC ends them, and after 60 s with no viewer. |
| Errors | The 0.9 wording and codes, as RFC 9457 problems that also carry `error` (what the 0.9 page read), `Retry-After` on 429. |

## Rows

Status: **done** = carried over and tested; **partial** = carried over but something is missing or differently placed (what is said); tests are Rust (`cargo test`, file in `crates/wittycouch/src`) or web (`npm test`).

| Row | Where | Test | Status |
|---|---|---|---|
| COU-001 status | `routes.rs` `status_body` | `tests::who_may_use_it` | done |
| COU-002 find | `hosts.rs` `find_route`, `sources.rs` FOUND | `finding_marks_what_was_added` | done (discovery itself: gamestream crate tests) |
| COU-003 hosts | `hosts.rs` | `each_persons_own`, `answers_give_nothing_away` | done; `no-sunshine` only when a PC does not answer as one |
| COU-004 add | `hosts.rs` `add` | `address_rules`, `adding_and_removing` | done |
| COU-005 rename | `hosts.rs` | `each_persons_own`, `adding_and_removing` | done |
| COU-006 remove | `hosts.rs` | `removing_a_pc_ends_its_streams`, `each_persons_own` | done |
| COU-007..009 pair | `hosts.rs` | `pairing_can_be_cancelled_and_reported`, `each_persons_own` | done |
| COU-010 apps | `apps.rs`, `sources.rs`, `routes.rs`, `commands.rs`, `store.rs` | `the_desktop_waits_behind_a_switch`, `each_persons_own`, `game_pictures_are_kept`, `the_screens_rows_are_the_persons_own_and_say_what_is_asked` (a "Read the list again" row runs `wittycouch:apps.refresh`) | **done**. The list is kept ten minutes and the row reads it again. A switch row, "Show the desktop too", saves on change (`wittycouch:apps.desktop`, kept for each person) and the desktop-like apps are listed only while it is on, or while one is running. The server leaves them out rather than `showIf`: that hides only a row that is itself a control, and these rows open the player |
| COU-011 art | `apps.rs`, `routes.rs` | `game_pictures_are_kept` | done |
| COU-012 play | `streams.rs` | `streams_through_the_library`, `as_many_streams_as_the_setting_says`, `play_requests_are_kept_to_their_ranges` | done |
| COU-013 wake | `hosts.rs` | `wake_needs_what_it_needs` | done |
| COU-014 quit | `hosts.rs` | `streams_through_the_library` (`end` with quit), screens test | done |
| COU-015..017 sessions | `streams.rs` | `streams_through_the_library` | done |
| COU-016 relay | `relay/` | `a_viewer_gets_media_and_sends_input`, `a_new_viewer_takes_over`, `the_stream_*`, `only_input_messages_pass`, `stun_is_spoken_exactly`, `media_candidates_follow_the_plan` | done against a fake event source and an in-process browser peer; **not proven against a real PC or a real browser** |
| COU-018 pairing security | gamestream crate | its tests | done there |
| COU-019 rate limit | `app.rs` | `attempts_are_limited_per_person` | done |
| COU-020..024 settings | `settings.rs`, `settings.json` | `settings_have_their_defaults_and_ranges`, `who_may_use_it`, `address_rules`, `as_many_streams...`, web `settings` test | done |
| COU-025 UDP port | `relay/net.rs`, `routes.rs`, `streams.rs`, `sources.rs`, `fail.rs` | `media_candidates_follow_the_plan` (the granted port, a refused grant, the wrong capability, a TCP-only grant), `with_no_udp_grant_no_udp_socket_is_bound_and_a_granted_port_still_works`, `with_no_udp_grant_a_game_does_not_play_in_the_page_and_says_why` | done: the port is granted by the host, not a setting; with no grant in-page play is refused with a reason (problem `udp-not-granted`) and its rows are the other ways to play; the sandbox itself is the SDK's to test |
| COU-026 publicIp, COU-027 stun | `relay/net.rs`, `relay/stun.rs`, `settings.json` | `a_stun_server_is_asked_and_its_answer_becomes_a_candidate` (a real UDP STUN responder on this machine), `the_public_address_and_stun_servers_are_the_administrators_to_set`, `media_candidates_follow_the_plan`, `stun_is_spoken_exactly` | done. Every administrator setting is also a row of the module's own page (`wittycouch-settings`), saved as it changes with `settings.save` (`the_settings_page_saves_every_server_setting_and_is_an_administrators`); the SDK still marks that command pending on the server. Not run against a STUN server on the internet |
| COU-028 packet size | `streams.rs` | `streams_through_the_library`, `only_a_pc_on_the_internet_is_remote` | done (1392 local; 1024 for a PC on the internet) |
| COU-029..031 play settings | `settings.json`, `web/player/prefs.ts`, `web/player/Player.tsx`, `web/player/host.ts`, `play.rs` (`PlayRequest::chosen`, `or_chosen`, `for_device`) | web `web/player/tests/prefs.test.mjs`, `test-web.mjs` (the play settings are each person's own and the page keeps no storage of its own); `each_persons_play_settings_are_read_from_their_own_and_held_to_their_limits`, `a_device_gets_its_own_play_defaults_until_the_person_chooses` | **done**. Each person's picture size (`playHeight`: 720, 1080, 1440, 2160), frame rate (`playFrameRate`: 30, 60, 90, 120) and bitrate (`playBitrate`: 2000 to 150000 kbps) are module settings with `x-witty-scope: person` and no default. The play view reads them with `witty.settings.get` and keeps the choice with `witty.settings.save` when a game starts; its own storage (`wms.moonlight` in `localStorage`) is gone and nothing is migrated. The server reads the person's values with the SDK's `Settings::get`: what a play request leaves out comes from them, then from the device (a phone 1280x720 at 60 on 10 Mbps, everything else 1920x1080 at 60 on 20 Mbps), and the bitrate follows the size and rate. A value outside the choices is no choice, and a request's numbers are clamped to 360-2160 lines, 24-120 frames and 1000-150000 kbps. A page of these settings in SDUI waits on `settings.save` entering the catalogue's `op` enum (`witty check` refuses it with SD1012 at 3c0665c: SDK gap) |
| COU-032 game menu | `web/player/input.ts` (`Pads`), `web/player/Player.tsx` | web `web/player/tests/input.test.mjs` (`the game menu opens after the pad combination is held, not before`, `while the menu is open the game is sent nothing, and starts from nothing held`) | done for the controller combination and the pause; the panel itself (React) was not opened in a browser: **partial**. Every stream starts muted; **Turn sound on** is on the picture and in this menu, and clicking the picture turns it on (built only) |
| COU-033 input | `web/player/input.ts`, `relay/input.rs` | web `web/player/tests/input.test.mjs`, `only_input_messages_pass` | **partial**: done for the messages and the controller poll; touch and pointer lock were not run in a browser |
| COU-034 ways to play per platform | `sources.rs` (`wittycouch.install`, mode client), `src/plan.ts`, `src/AddPc.tsx`, `screens.json` | web `plan.test.mjs`, `each_platform_is_told_where_to_get_its_client_app`, screens test | done: web and desktop play in the page; Android, Android TV, iPhone/iPad and Apple TV pages say to use the PC's client app and have a row that opens its download page (`external`). SDK gaps: the module cannot tell which app asks (the page picks by `when.platform`), and there is no `copy` action in the pinned catalogue, so the command to copy (in `plan.ts`, tested) is only on the web page |
| COU-035 install guidance | `src/plan.ts`, `src/AddPc.tsx` | web `plan.test.mjs` | done |
| COU-036 list page | `screens.json`, `sources.rs`, `src/AddPc.tsx` | screens tests, `a_pc_page_waits_for_a_wake_up_and_offers_again_when_it_is_late` | done: after a wake-up signal an asleep PC's page shows "Waiting for it to answer" (no button) and after `Tuning::wake_late` (120 s, as Go) offers "Try again". The page is drawn from the server (Lists, sources, commands) with no hand-built part |
| COU-037 play page | `screens.json` `wittycouch-play`, view `play` | web `test-web.mjs` | done (not run in a browser) |
| COU-038 settings section | `settings.json` | web test | done |
| COU-039 pages, sources, commands, nav | `screens.json` | `tests/screens.rs`, web test, `witty check --strict` | done; the nav entry is in `navigation`, not `extends.menus` (the SDK offers `navigation`) |
| COU-040 uninstall | `data.uninstall: "ask"` | `witty check` | done |
| COU-041 user deleted | `routes.rs`, `app.rs` | `an_account_that_goes_takes_its_streams`, `each_persons_own` | done |
| COU-042 relay watch | `relay/mod.rs` | `a_stream_nobody_watches_ends`, `closing_ends_a_stream_the_library_stopped_reading` | done (the library is in-process, so "the program stopped" is the library's events ending) |
| COU-043 caches | `apps.rs` | `game_pictures_are_kept` | done |
| COU-044 wake limits | `hosts.rs` | `wake_needs_what_it_needs` | done |
| COU-045 pairing time | `hosts.rs` | `pairing_can_be_cancelled_and_reported` | done (3 min; the 3-minute wait itself is the gamestream crate's) |
| COU-046 identity key | `app.rs` | `each_persons_own` | done |
| COU-047 CI | `.github/workflows` from `witty workflows` | n/a | done |
| COU-048 real-server test | none | none | **todo (hardware)**: needs a real game PC running a game-stream server on the network and a real browser to see media arrive. Nothing here has one, and the control client's fake PC and the in-process peer already cover everything that can be run without |

Go tests and what became of them: TestWhoMayUseIt, TestAddressRules, TestAnswersGiveNothingAway, TestFailureTakesAsLongWhateverHappened, TestRateLimit, TestEachPersonsOwn, TestStreamsThroughTheProgram, TestSessionAddressIsRebuilt and TestGamePicturesAreKept are Rust tests of the same names (snake case). TestNoProgramSaysSo, TestStartValuesStayOnTheirLine, TestCheckProgramIsGivenNothing and TestSpeaksProtocolIsExact are obsolete (no program). TestStreamStartsAndEnds, TestStreamFailures, TestOnlyInputMessagesPass, TestOfferAfterTheEndIsRefused and TestViewerGetsMediaAndSendsInput are in `tests/relay.rs`. TestSDUIFile/TestServerReadsIt, TestManifestFitsThisServer and TestIntegrationFile became `tests/screens.rs`, `scripts/test-web.mjs` and `witty check`. TestPlanPerDevice, TestHostileAppNames, TestAppNameStaysOneWordInEachShell and TestInstallLinksAreTheProjects are `tests/plan.test.mjs`.

## Beyond Go

Things 0.10 does that the Go module never did. Tests are Rust (`cargo test`) or web (`npm test`).

| Row | Where | Test | Status |
|---|---|---|---|
| COU-X01 one shared player | `web/player/` (the package export `@wittywilla/wittycouch/player`): `Player.tsx`, `host.ts`, `input.ts`, `prefs.ts`, `witty.js`, `player.css`, `mount.tsx`, and the new `session.ts`, `stats.ts`, `quality.ts`. `src/host.ts` and `src/view-play.tsx` are only this module's routes and a call to `mountPlayer` | web `web/player/tests/*.test.mjs` (moved with the code), `tests/host.test.mjs`, `test-web.mjs` | done. WittyRigs builds the same files from this repository at a pinned commit (its `package.json` depends on it by commit, the same commit its `Cargo.toml` pins the crates at, and a test of its own says they are the same). The page was built and unit tested, not opened in a browser |
| COU-X02 wake and play in one step | `starts.rs` (`Starts`, `Start::awake`, `Wait`), `streams.rs` (`start_stream_inner`, `waited_error`, `start_progress`, `start_cancel`), `routes.rs` (`GET` and `DELETE /start`), `web/player/Player.tsx` | `playing_on_a_sleeping_pc_wakes_it_waits_and_starts`, `a_pc_that_does_not_wake_in_time_is_given_up_on_with_a_message`, `a_start_that_is_waiting_for_a_pc_can_be_given_up`, `a_pc_that_cannot_be_woken_says_so_at_once` (the fake PC drops its connections while it is `asleep`) | done. Play on a PC that does not answer sends the wake-up signal (the same one, at most once in ten seconds), asks the PC every `Tuning::wake_wait.every` (3 s) for up to `wake_wait.limit` (120 s), and starts the game when it answers. The page asks `GET /start` while it waits and says "Waking the PC…", then "Starting…", with Cancel (`DELETE /start`). A PC with no known hardware address is told as before. Not run against a PC that really sleeps |
| COU-X03 reconnect | `web/player/session.ts` (`Reconnector`), `Player.tsx` | web `web/player/tests/session.test.mjs`; the relay side is `a_new_viewer_takes_over` | done. A connection that fails, or stays "disconnected" for 3 s, is joined again with the same stream (a new offer; the game keeps running) after 0.5, 1, 2, 4 and 8 s, with the banner "Joining the game again (try n of 5)" and Leave; then the page says so and offers Try again. A stream the module says is gone (404) is not tried again. The stream waits one minute for a browser (`NO_VIEWER_LIMIT`), which is more than all five tries |
| COU-X04 stats overlay | `web/player/stats.ts`, `Player.tsx` (menu, or Ctrl+Alt+Shift+S) | web `web/player/tests/stats.test.mjs` | done: picture size, frames a second, bitrate that arrives, round trip, packets lost, from `getStats()`, one sample a second and only while it is shown or the automatic quality is on |
| COU-X05 automatic quality | `web/player/quality.ts`, `Player.tsx` (`restartAt`) | web `web/player/tests/quality.test.mjs` (fed stats of every kind) | done. After 6 poor samples in a row (2 % lost, 8 % of frames late, or under 60 % of the frames asked for) the bitrate steps down (to 70, 50 and 35 % of the choice) and then the picture size, never below 2 Mbps or 720 lines; after 30 good ones in a row it steps back up, one step at a time, and never above the person's choice, waiting twice as long after each way up that did not hold (at most 240). A step restarts the stream at the new numbers (the game is picked up where it is, as when a person plays again), and the menu turns it off. Not run against a real connection |

## What is not proven

Nothing here was run against a real Sunshine-compatible PC, a real browser, controllers, or a real STUN server. The in-process browser peer proves ICE, DTLS, media in the right order, key-frame waiting and both data channels against the relay's own str0m side, not against a browser's WebRTC stack. The page was built and unit tested, not opened.

## Windows

Nothing in the module is platform specific. `if-addrs` lists interface addresses on Windows too. Two things to check there: the shared media socket binds `0.0.0.0` (the firewall prompt appears for `wittycouch.exe` the first time), and `relay::rtc::local_for` finds the interface for a peer by connecting a UDP socket, which Windows supports. Build with the same commands; esbuild and node tests run unchanged.

## What the SDK lacks for this

- A view cannot tell the module which app is asking; the screens pick wording by `when.platform`.
- A sandboxed view has no web storage; a per-person setting a view can write would hold the play choices.
- A form control for an address in screens (the view `add` does it instead).
