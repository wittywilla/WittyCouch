# Rust port: gamestream

The Go package `gamestream` (and `gamestream/fake`) is now the crate `crates/wittycouch-gamestream`.
It is the control client for a game PC: identity, pairing, server info, app list and art, launch,
resume and quit, address rules, discovery, Wake-on-LAN and the PC's web interface (PIN typing). The
stream itself is another crate's job; `launch` and `resume` return the RTSP address and the input
key and IV it needs.

The `fake` cargo feature adds `wittycouch_gamestream::fake`, a stand-in game PC on 127.0.0.1 that
WittyRigs' tests can use too.

## Rows

Rows are in `docs/plans/parity/tuner-couch-relay.md` (COU-*) and `modules-sdk.md` (RIG-*). Only
behaviour whose Go source was in `gamestream/` is covered here; the rest (routes, stores, UI,
limits per user, caching) belongs to the crates that use this one.

| Row | What | Rust test | Status |
|---|---|---|---|
| COU-002 | Discovery: `_nvstream._tcp`, replies parsed, private addresses only, up to 32 kept | `discover::tests::discovery_parsing`, `a_search_keeps_so_many_pcs`, `compressed_names_and_loops`, `mutations_never_panic` | done (the live multicast search has no test: it needs a network) |
| COU-004 | Address rules: class (private, loopback, public, unusable), port 47989 default, address cleaning | `address::tests::clean_address_accepts_and_refuses`, `classify_table`, `policy`, `check_address_picks_the_least_safe`; `policy_stops_connections` | done (the per-user limit of 32 and the admin-only custom ports are the API's) |
| COU-006 | Forgotten PC: not-paired answers | `unpaired_and_forgotten` | done (removing stored data is the API's) |
| COU-007 | Pairing with a 4-digit PIN, 3 minute timeout | `pairing`, `wrong_pin`, `pair_nobody_types`, `pair_old_host`, `pair_cancelled`, `pair_twice_at_once_is_refused` | done |
| COU-010 | App list and art | `apps_and_art` | partial: titles clipped, art checked and limited here; the 500 cap, sorting and cache are the API's |
| COU-013 | Wake-on-LAN: ports 9 and 47009, group addresses refused | `wake::tests::magic_packet_and_macs`, `wake_sends` | partial: the once-per-10-s limit is the API's |
| COU-014 | Quit | `launch_and_quit` | done (the 60 s limit is the API's; here the call takes at most 40 s, as in Go) |
| COU-018 | Pinned certificate, imposter and wrong PIN | `imposter_in_pairing`, `pc_that_doesnt_know_the_pin`, `pinning` | done |
| COU-022 | Address policy for the internet setting | `policy_stops_connections` | done |
| COU-044 | Wake retries | `wake::tests::wake_sends` | partial: sending only; the retry timer is the API's |
| COU-045 | Pairing timeout | `pair_nobody_types`, `bad_pins_never_leave` | done |
| COU-046 | Identity per user, reused, device name WittyMediaServer | `identity_kept_and_reused` | done |
| COU-048 | Real-server test, opt-in | `tests/real.rs::real_server` (`#[ignore]`, needs `WITTYCOUCH_REAL`) | done; partial vs Go: no wrong-PIN-against-real and no web-PIN-for-a-second-device steps |
| RIG-066 | Address rules for PCs (`CheckAddress`) | `check_address_picks_the_least_safe`, `policy_stops_connections` | done |
| (client) | Server info: state, busy, running app, versions, codecs, MAC, ports | `pairing`, `launch_and_quit`, `failures` (garbage, endless, refused) | done |
| (client) | Launch and resume return RTSP URL, key and IV | `launch_and_resume_give_the_session` | done |
| (client) | Type a PIN through the web interface | `submit_pin`, `pinning` | done |
| (client) | Messages match the Go wording | `messages_match_the_old_ones` | done |

## Decisions

- **Own small HTTP/1.1 client** over tokio TCP (plus tokio-rustls), parsed with `httparse`, instead of
  reqwest or hyper: one request per connection is all these questions need, and it keeps the binary
  and the idle cost small. Bodies are limited as in Go (4 MiB answers, 8 MiB art); chunked, sized and
  close-delimited bodies are read; redirects are refused.
- **Pinning** is a rustls certificate verifier that compares the server's certificate byte for byte
  and ignores names and dates, like the Go `VerifyConnection`. A mismatch becomes `Error::CertChanged`.
  The handshake signatures are still checked, by rustls' ring provider.
- **Crypto**: `rsa` only to make keys, sign and verify; `ring` (through rustls) for TLS and for the
  ECDSA P-256/P-384 branch of the server's pairing signature; `aes` ECB by hand for the pairing
  messages; `rcgen` and `x509-cert` for the certificate. No aws-lc (C build, hard on Windows).
  Dev builds optimise dependencies (`profile.dev.package."*"`) because RSA key generation is far too
  slow unoptimised.
- **Errors** are one `Error` enum whose `Display` is the Go message word for word; sentinel errors
  are variants, so `matches!`/`==` replace `errors.Is`. `Blocked` keeps the reason.
- **Cancel and timeouts**: dropping a future cancels it. `pair` also takes a `CancelToken` (the Go
  context) and a limit (3 minutes, `pair_within` for another). As in Go, running out of time while
  the first request waits is `PairTimedOut`; in later steps it is `NoAnswer`; cancelling is
  `Cancelled`. Question timeouts are the Go ones: 5 s (3x for art and the web interface), 40 s for
  launch and quit.
- **Policy** is checked on literal addresses before connecting and on every address a name resolves
  to. Disallowed addresses are skipped; if none is left the first reason is returned.
- **Discovery** hand-parses the DNS replies (about 100 lines, every read bounds-checked, name
  compression loops cut off) over one short-lived UDP socket per private IPv4 interface, instead of
  an mDNS crate that keeps a daemon thread alive. Nothing runs when it isn't called. The reply parser
  is hammered by a deterministic mutation test in place of Go's fuzz target.
- **Wake** is synchronous (a few UDP sends) and takes no runtime.
- **`serverinfo`** also exposes `HttpsPort` and `ExternalPort`, and `Info::busy()`; Go ignored them.
- **JSON** for the web interface uses `serde_json::Value`, tolerant like Go's decoder.
- **Not ported**: `Identity.UnmarshalJSON` (finding an identity from stored JSON by folder); callers
  use `Identity::load_or_create(dir)` and `Identity::dir`. Go's fuzz target `FuzzParseAnswer`
  (replaced as above).
- The `fake` feature also adds `Client::peek_web_cert`, which trusts a certificate blindly. It exists
  only so the opt-in real-server test can type a first PIN; it is not compiled without the feature.
- Test run uses real RSA keys for every identity; the fake shares one server key per process.

## Windows

- Nothing here is Unix-only. The key file is written with mode 0600 on Unix; on Windows the data
  folder's permissions apply, as before. The identity test checks the mode on Unix only.
- Connection refused is detected by kind and by the word "refused" in the message, as Windows words
  it differently.
- The fake picks three nearby ports in 20000-40000, away from the range Windows hands out.
- Discovery and Wake enumerate interfaces with `if-addrs` (works on Windows). Wake-on-LAN
  broadcasts go out through the default route's socket binding; a machine with several adapters may
  need the PC's last address to reach another subnet, as in Go.
- Not yet run on Windows by this port (the build machine is a Mac); `cargo test --all-features` is
  what to run there.
