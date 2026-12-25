// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's routes, screens and stream, against the control client's fake game PC, and a fake
//! source of the stream's events where the real library would need a real PC. The page's own tests
//! are in `tests/` (`npm test`).

mod browser;
mod real;
mod relay;
mod screens;

use crate::{
    app::{App, Tuning},
    fail::Fail,
    relay::{HostStream, Launcher},
    settings::{Access, Settings, Who},
    store::Store,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;
use wittycouch_gamestream::fake::Sunshine;
use wittycouch_host::{Event, Input, OpusConfig, SendError, StreamConfig};

pub fn who(id: &str, admin: bool, kind: &str, limited: bool) -> Who {
    Who { id: id.into(), admin, kind: kind.into(), limited }
}
pub fn admin() -> Who {
    who("1", true, "adult", false)
}
pub fn adult() -> Who {
    who("2", false, "adult", false)
}
pub fn adult2() -> Who {
    who("3", false, "adult", false)
}
pub fn kid() -> Who {
    who("4", false, "kids", false)
}
pub fn guest() -> Who {
    who("5", false, "guest", false)
}
pub fn limited() -> Who {
    who("6", false, "adult", true)
}

/// Everything the fake stream was asked, and what it can be made to say.
#[derive(Default)]
pub struct FakeHost {
    pub events: Mutex<Option<mpsc::Sender<Event>>>,
    pub inputs: Mutex<Vec<Input>>,
    pub configs: Mutex<Vec<StreamConfig>>,
    pub stopped: AtomicBool,
    /// What the next stream says when it starts, in place of beginning.
    pub start_with: Mutex<Option<Event>>,
    /// Starting says nothing at all.
    pub silent: AtomicBool,
}

impl FakeHost {
    pub fn say(&self, e: Event) {
        let tx = self.events.lock().unwrap().clone();
        tx.expect("a stream is running").try_send(e).expect("the stream takes it");
    }
    pub fn inputs(&self) -> Vec<Input> {
        self.inputs.lock().unwrap().clone()
    }
}

struct FakeStream(Arc<FakeHost>);

impl HostStream for FakeStream {
    fn send(&self, input: Input) -> Result<(), SendError> {
        if self.0.stopped.load(Ordering::SeqCst) {
            return Err(SendError::Closed);
        }
        self.0.inputs.lock().unwrap().push(input);
        Ok(())
    }
    fn stop(&self) {
        self.0.stopped.store(true, Ordering::SeqCst);
        self.0.events.lock().unwrap().take();
    }
}

/// A launcher whose streams do what the test says.
pub fn fake_launcher(f: &Arc<FakeHost>) -> Launcher {
    let f = f.clone();
    Arc::new(move |config: StreamConfig| {
        let (tx, rx) = mpsc::channel(256);
        f.stopped.store(false, Ordering::SeqCst);
        f.configs.lock().unwrap().push(config.clone());
        if !f.silent.load(Ordering::SeqCst) {
            let first = f.start_with.lock().unwrap().take();
            match first {
                Some(e) => {
                    let _ = tx.try_send(e);
                }
                None => {
                    let _ = tx.try_send(Event::Started);
                    let _ = tx.try_send(Event::VideoSetup { format: 1, width: config.width, height: config.height, fps: config.fps });
                    let _ = tx.try_send(Event::AudioSetup(OpusConfig {
                        sample_rate: 48_000,
                        channels: 2,
                        streams: 1,
                        coupled_streams: 1,
                        samples_per_frame: 240,
                        mapping: [0, 1, 0, 0, 0, 0, 0, 0],
                    }));
                }
            }
        }
        *f.events.lock().unwrap() = Some(tx);
        (Arc::new(FakeStream(f.clone())), rx)
    })
}

/// A module over a temporary folder, and a fake PC to talk to.
pub struct Rig {
    pub app: Arc<App>,
    pub dir: tempfile::TempDir,
    pub set: Settings,
    pub host: Arc<FakeHost>,
}

pub fn tuning() -> Tuning {
    Tuning {
        allow_loopback: true,
        answer_wait: Duration::from_millis(30),
        loopback_media: true,
        no_viewer_limit: Duration::from_secs(5),
        start_limit: Duration::from_secs(3),
        ..Tuning::default()
    }
}

impl Rig {
    pub fn new() -> Rig {
        Rig::with(tuning())
    }

    pub fn with(t: Tuning) -> Rig {
        let dir = tempfile::tempdir().expect("a folder");
        let host = Arc::new(FakeHost::default());
        let app = App::new(dir.path().to_path_buf(), Store::open(dir.path()).expect("a store"), fake_launcher(&host), t);
        // Ports other than the usual one are for the fake PC, which isn't on it. The stream's UDP is
        // granted explicitly, any free port (0), so tests running at once don't share one.
        Rig { app, dir, set: Settings { custom_ports: true, media_port: Some(0), ..Settings::default() }, host }
    }

    pub async fn add(&self, f: &Sunshine, u: &Who) -> crate::hosts::HostView {
        self.app.add(u, &self.set, &format!("127.0.0.1:{}", f.port()), "").await.expect("the PC is added")
    }

    pub async fn pair(&self, f: &Sunshine, u: &Who, id: i64) {
        let p = self.app.start_pair(u, &self.set, &id.to_string()).await.expect("pairing starts");
        assert_eq!(p.state, "waiting");
        assert_eq!(p.pin.len(), 4);
        assert!(f.wait_for_pairing(Duration::from_secs(10)).await, "the PC was never asked");
        assert!(f.type_pin(&p.pin), "the PIN wasn't taken");
        for _ in 0..500 {
            let s = self.app.pair_status(u, &self.set, &id.to_string()).unwrap();
            if s.state == "paired" {
                return;
            }
            assert_ne!(s.state, "failed", "{}", s.message);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("pairing never finished");
    }

    pub async fn paired(&self, f: &Sunshine, u: &Who) -> i64 {
        let h = self.add(f, u).await;
        self.pair(f, u, h.id).await;
        h.id
    }
}

pub async fn fake_pc() -> Sunshine {
    Sunshine::start().await.expect("a fake PC")
}

fn code<T>(r: Result<T, Fail>) -> u16 {
    r.err().expect("it should have been refused").status
}

// ------------------------------------------------------------------ who may use it

#[tokio::test]
async fn who_may_use_it() {
    let rig = Rig::new();
    let mut set = rig.set.clone();
    assert!(admin().allowed(&set) && adult().allowed(&set), "admins and adults start with it on");
    assert!(
        !kid().allowed(&set) && !guest().allowed(&set) && !limited().allowed(&set),
        "kids, guests and limited accounts start without it"
    );
    assert!(!who("", false, "", false).allowed(&set), "nobody");
    for u in [kid(), guest(), limited()] {
        assert_eq!(code(rig.app.hosts(&u, &set).await), 403);
        assert_eq!(code(rig.app.add(&u, &set, "192.168.1.2", "").await), 403);
        assert_eq!(code(rig.app.find_route(&u, &set).await), 403);
        assert_eq!(code(rig.app.start_pair(&u, &set, "1").await), 403);
        assert_eq!(code(rig.app.play(&u, &set, "1", "1", Default::default()).await), 403);
    }
    set.access = Access::Admins;
    assert!(!adult().allowed(&set) && admin().allowed(&set), "admins only");
    set.access = Access::Everyone;
    assert!(kid().allowed(&set) && guest().allowed(&set), "everyone");
    let a = crate::routes::status_body(&admin(), &set);
    assert_eq!((a["program"].as_bool(), a["ready"].as_bool(), a["access"].as_str()), (Some(true), Some(true), Some("everyone")));
    assert!(a["credits"].as_array().is_some_and(|c| !c.is_empty()));
    assert!(crate::routes::status_body(&adult(), &set).get("program").is_none(), "an adult was told about the program");
}

#[test]
fn settings_have_their_defaults_and_ranges() {
    use serde_json::json;
    let d = Settings::from_values(&Default::default());
    assert_eq!(d, Settings::default());
    assert_eq!(
        (d.access, d.private, d.internet, d.custom_ports, d.max_streams, d.media_port),
        (Access::Adults, true, true, false, 2, None)
    );
    let v = |k: &str, v: serde_json::Value| Settings::from_values(&[(k.to_owned(), v)].into_iter().collect());
    assert_eq!(v("access", json!("everyone")).access, Access::Everyone);
    assert_eq!(v("access", json!("nobody")).access, Access::Adults);
    assert_eq!(v("maxStreams", json!(99)).max_streams, 16);
    assert_eq!(v("maxStreams", json!(0)).max_streams, 2);
    assert_eq!(v("maxStreams", json!(3)).max_streams, 3);
    // Only the declared types count: text where a number or yes/no belongs is not set.
    assert_eq!(v("maxStreams", json!("3")).max_streams, 2);
    assert!(v("internet", json!("0")).internet, "text isn't a yes/no");
    assert!(!v("private", json!(false)).private && !v("internet", json!(false)).internet && v("customPorts", json!(true)).custom_ports);
    assert_eq!(v("stun", json!("stun:a.example:3478, b.example")).stun_servers(), ["stun:a.example:3478", "b.example"]);
}

#[tokio::test]
async fn address_rules() {
    let rig = Rig::with(Tuning { allow_loopback: false, ..tuning() });
    let mut set = Settings { custom_ports: false, ..rig.set.clone() };
    for a in [
        "169.254.169.254",
        "224.0.0.251",
        "0.0.0.0",
        "fe80::1",
        "http://192.168.1.2",
        "192.168.1.2/admin",
        "user@pc",
        "pc?x=1",
        "::ffff:169.254.169.254",
    ] {
        assert_eq!(code(rig.app.add(&admin(), &set, a, "").await), 400, "admin {a:?}");
        assert_eq!(code(rig.app.add(&adult(), &set, a, "").await), 400, "adult {a:?}");
    }
    for a in ["127.0.0.1", "::1", "localhost", "127.0.0.2"] {
        let f = rig.app.add(&adult(), &set, a, "").await.expect_err(a);
        assert!(f.status == 400 && f.message.contains("this server"), "{a:?}: {f}");
    }
    let f = rig.app.add(&adult(), &set, "192.168.1.2:22", "").await.unwrap_err();
    assert!(f.status == 400 && f.message.contains("usual port"), "another port: {f}");
    set.private = false;
    let f = rig.app.add(&adult(), &set, "192.168.1.2", "").await.unwrap_err();
    assert!(f.status == 400 && f.message.contains("own network"), "private off: {f}");
    set.private = true;
    set.internet = false;
    let f = rig.app.add(&adult(), &set, "8.8.8.8", "").await.unwrap_err();
    assert!(f.status == 400 && f.message.contains("internet"), "internet off: {f}");
    assert_eq!(rig.app.store.count("2"), 0, "something was stored");
}

#[tokio::test]
async fn answers_give_nothing_away() {
    let rig = Rig::new();
    let mut f = fake_pc().await;
    f.settings().garbage = true;
    let addr = format!("127.0.0.1:{}", f.port());
    let a = rig.app.add(&adult(), &rig.set, &addr, "").await.unwrap_err();
    f.settings().garbage = false;
    f.close().await;
    let b = rig.app.add(&adult(), &rig.set, &addr, "").await.unwrap_err();
    assert_eq!((a.status, b.status), (502, 502));
    assert_eq!(a, b, "a printer and nothing at all read the same");
    // An administrator is told more.
    let c = rig.app.add(&admin(), &rig.set, &addr, "").await.unwrap_err();
    assert_ne!(a.message, c.message);
}

#[tokio::test]
async fn failure_takes_as_long_whatever_happened() {
    let wait = Duration::from_millis(300);
    let start = std::time::Instant::now();
    crate::hosts::pad_failure(&adult(), start, wait).await;
    assert!(start.elapsed() >= Duration::from_millis(250), "an adult's answer came after {:?}", start.elapsed());
    let start = std::time::Instant::now();
    crate::hosts::pad_failure(&admin(), start, wait).await;
    assert!(start.elapsed() < Duration::from_millis(100), "an administrator waited {:?}", start.elapsed());
}

#[tokio::test]
async fn attempts_are_limited_per_person() {
    let rig = Rig::new();
    let mut f = fake_pc().await;
    f.settings().garbage = true;
    let addr = format!("127.0.0.1:{}", f.port());
    let mut hit = None;
    for _ in 0..crate::app::ATTEMPTS_LIMIT + 3 {
        if let Err(e) = rig.app.add(&adult(), &rig.set, &addr, "").await
            && e.status == 429
        {
            hit = Some(e);
            break;
        }
    }
    assert_eq!(hit.expect("attempts were never limited").retry_after, Some(600), "no Retry-After");
    let other = rig.app.add(&adult2(), &rig.set, &addr, "").await.unwrap_err();
    assert_ne!(other.status, 429, "another account was limited too");
    assert!(rig.app.try_attempt(&admin()), "an administrator is never limited");
    f.close().await;
}

// ------------------------------------------------------------------ one person's PCs

#[tokio::test]
async fn each_persons_own() {
    let rig = Rig::new();
    let f = fake_pc().await;
    let set = &rig.set;
    let h = rig.add(&f, &adult()).await;
    assert!(!h.paired && h.state == "not-paired", "{h:?}");
    rig.pair(&f, &adult(), h.id).await;
    let list = rig.app.hosts(&adult(), set).await.unwrap();
    assert!(list.len() == 1 && list[0].paired && list[0].state == "online", "{list:?}");
    let body = serde_json::to_string(&list).unwrap();
    assert!(!body.contains("BEGIN") && !body.contains(&f.settings().mac), "a secret: {body}");
    let id = h.id.to_string();
    let apps = rig.app.apps(&adult(), set, &id, false).await.unwrap();
    assert_eq!(apps.len(), 3, "{apps:?}");
    for a in &apps {
        match a.title.as_str() {
            "Desktop" => assert!(a.is_desktop && !a.has_art, "{a:?}"),
            "Space Game" => assert!(!a.is_desktop && a.has_art, "{a:?}"),
            _ => {}
        }
    }
    let art = rig.app.art(&adult(), set, &id, "7").await.unwrap();
    assert_eq!(art.content_type, "image/png");
    assert!(rig.app.hosts(&adult2(), set).await.unwrap().is_empty(), "another account sees PCs");

    // Everything of someone else's is not found.
    let b = adult2();
    assert_eq!(code(rig.app.apps(&b, set, &id, false).await), 404);
    assert_eq!(code(rig.app.art(&b, set, &id, "7").await), 404);
    assert_eq!(code(rig.app.play(&b, set, &id, "7", Default::default()).await), 404);
    assert_eq!(code(rig.app.start_pair(&b, set, &id).await), 404);
    assert_eq!(code(rig.app.pair_status(&b, set, &id)), 404);
    assert_eq!(code(rig.app.remove(&b, set, &id).await), 404);
    assert_eq!(code(rig.app.rename(&b, set, &id, "mine").await), 404);
    assert_eq!(code(rig.app.wake(&b, set, &id)), 404);
    assert_eq!(code(rig.app.quit(&b, set, &id).await), 404);
    assert_eq!(code(rig.app.apps(&adult(), set, "x", false).await), 400, "a bad id");

    let hb = rig.add(&f, &b).await;
    assert!(!hb.paired && hb.state == "not-paired", "the same PC for another account: {hb:?}");
    assert_eq!(code(rig.app.apps(&b, set, &hb.id.to_string(), false).await), 502, "apps with no pairing");
    let (ia, ib) = (rig.app.identity("2").await.unwrap(), rig.app.identity("3").await.unwrap());
    assert!(ia.id != ib.id && ia.cert_pem != ib.cert_pem, "two accounts share a certificate");
    let r = rig.app.rename(&adult(), set, &id, "Den").await.unwrap();
    assert_eq!(r.name, "Den");
    assert_eq!(code(rig.app.rename(&adult(), set, &id, "   ").await), 400);

    // What the screens are given.
    let host_req = |id: &str| witty::module::SourceRequest { params: [("host".to_owned(), serde_json::json!(id))].into(), ..none_req() };
    let rows = rig.app.rows(&adult(), set, crate::sources::HOSTS, &none_req()).await;
    assert!(rows.len() == 1 && rows[0]["route"].as_str().unwrap().contains(crate::sources::PAGE_HOST), "{rows:?}");
    assert!(rig.app.rows(&b, set, crate::sources::HOST, &host_req(&id)).await.is_empty(), "another account's PC");
    let rows = rig.app.rows(&adult(), set, crate::sources::HOST, &host_req(&id)).await;
    assert!(rows.len() >= 2 && rows[rows.len() - 1]["action"]["op"] == crate::sources::CMD_REMOVE, "{rows:?}");
    let rows = rig.app.rows(&adult(), set, crate::sources::APPS, &host_req(&id)).await;
    assert!(rows.len() == 4 && rows[2]["id"] == "desktop" && !rows[0].contains_key("action"), "the desktop is behind its switch: {rows:?}");
    assert_eq!(rows[3]["id"], "refresh", "the list can be read again");
    assert!(rows[0]["route"].as_str().unwrap().starts_with("/page/wittycouch-play?item="), "{rows:?}");
    assert!(rig.app.rows(&kid(), set, crate::sources::HOSTS, &none_req()).await.is_empty(), "a kid's rows");

    rig.app.forget_user("3");
    assert!(rig.app.hosts(&b, set).await.unwrap().is_empty(), "after the account went");
    assert!(!rig.dir.path().join("identities").join(crate::app::folder_of("3")).exists(), "its key stayed");
    let gone = rig.app.remove(&adult(), set, &id).await.unwrap();
    assert!(gone["note"].as_str().unwrap().contains("paired devices"), "{gone}");
}

pub fn none_req() -> witty::module::SourceRequest {
    witty::module::SourceRequest::default()
}

#[tokio::test]
async fn adding_and_removing() {
    let rig = Rig::new();
    let f = fake_pc().await;
    let h = rig.app.add(&adult(), &rig.set, &format!("127.0.0.1:{}", f.port()), "  My PC  ").await.unwrap();
    assert_eq!((h.name.as_str(), h.port), ("My PC", f.port()));
    // The same PC again is the same entry, found where it is now.
    let again = rig.add(&f, &adult()).await;
    assert_eq!(again.id, h.id);
    assert_eq!(rig.app.hosts(&adult(), &rig.set).await.unwrap().len(), 1);
    let kept = rig.app.store.hosts_of("2");
    assert!(kept[0].created_at > 0 && kept[0].mac.is_empty());
    // The limit of 32 per person.
    for n in 0..crate::app::HOST_LIMIT {
        rig.app.store.upsert("2", &format!("pc{n}"), "10.0.0.1", 0, &format!("uuid-{n}"), false).unwrap();
    }
    assert_eq!(code(rig.app.add(&adult(), &rig.set, &format!("127.0.0.1:{}", f.port()), "").await), 409);
    // A long name is cut.
    assert_eq!(rig.app.rename(&adult(), &rig.set, &h.id.to_string(), &"x".repeat(101)).await.unwrap_err().status, 400);
    // The list survives a restart.
    let store = Store::open(rig.dir.path()).unwrap();
    assert_eq!(store.count("2"), crate::app::HOST_LIMIT + 1);
}

#[tokio::test]
async fn finding_marks_what_was_added() {
    let f = fake_pc().await;
    let found = wittycouch_gamestream::Found { name: "x".into(), address: "127.0.0.1".into(), port: f.port() };
    let rig = Rig::with(Tuning { found: Some(vec![found]), ..tuning() });
    let list = rig.app.find_route(&adult(), &rig.set).await.unwrap();
    assert!(list.len() == 1 && !list[0].added && list[0].port == f.port(), "{list:?}");
    rig.add(&f, &adult()).await;
    let list = rig.app.find_route(&adult(), &rig.set).await.unwrap();
    assert!(list[0].added, "{list:?}");
    let off = Settings { private: false, ..rig.set.clone() };
    assert!(rig.app.find_route(&adult(), &off).await.unwrap().is_empty(), "nothing is looked for on a network that isn't allowed");
    let rows = rig.app.rows(&adult(), &rig.set, crate::sources::FOUND, &none_req()).await;
    assert!(rows[0]["trailing"] == "Added" && !rows[0].contains_key("action"), "{rows:?}");
}

#[tokio::test]
async fn wake_needs_what_it_needs() {
    let rig = Rig::new();
    let f = fake_pc().await;
    let id = rig.paired(&f, &adult()).await.to_string();
    // The PC's hardware address is learned from its answer.
    rig.app.hosts(&adult(), &rig.set).await.unwrap();
    let mac = rig.app.store.host_of("2", id.parse().unwrap()).unwrap().mac;
    assert_eq!(mac, f.settings().mac);
    assert!(rig.app.wake(&adult(), &rig.set, &id).unwrap()["note"].as_str().unwrap().contains("wake-up signal"));
    // At most once every ten seconds.
    assert!(rig.app.wake(&adult(), &rig.set, &id).unwrap().get("note").is_none());
    let public = rig.app.store.upsert("2", "far", "8.8.8.8", 0, "far", true).unwrap();
    rig.app.store.set_mac(public.id, "aa:bb:cc:dd:ee:ff").unwrap();
    assert_eq!(code(rig.app.wake(&adult(), &rig.set, &public.id.to_string())), 409);
    let none = rig.app.store.upsert("2", "none", "10.0.0.9", 0, "none", false).unwrap();
    assert_eq!(code(rig.app.wake(&adult(), &rig.set, &none.id.to_string())), 409);
}

/// Waits (a little at a time) until what a person's start is waiting for is `phase`.
async fn start_is(rig: &Rig, who: &Who, phase: &str) {
    for _ in 0..400 {
        if rig.app.start_progress(who)["phase"] == phase {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never {phase}: {}", rig.app.start_progress(who));
}

/// A module whose PC was woken for a game is asked every 40 ms for up to `limit`.
fn waking(limit: Duration) -> Rig {
    Rig::with(Tuning { wake_wait: crate::starts::Wait { every: Duration::from_millis(40), limit }, ..tuning() })
}

#[tokio::test]
async fn playing_on_a_sleeping_pc_wakes_it_waits_and_starts() {
    let rig = waking(Duration::from_secs(20));
    let f = fake_pc().await;
    let id = rig.paired(&f, &adult()).await.to_string();
    // The PC's hardware address is learned from its answer, which is what a wake-up needs.
    rig.app.hosts(&adult(), &rig.set).await.unwrap();
    assert_eq!(rig.app.start_progress(&adult())["phase"], serde_json::Value::Null, "nothing is on its way");
    f.settings().asleep = true;
    let (app, set, who, host) = (rig.app.clone(), rig.set.clone(), adult(), id.clone());
    let playing = tokio::spawn(async move { app.play(&who, &set, &host, "7", Default::default()).await });
    start_is(&rig, &adult(), "waking").await;
    assert_eq!(rig.app.start_progress(&adult2())["phase"], serde_json::Value::Null, "it is this person's alone");
    assert!(!playing.is_finished(), "it gave up on a sleeping PC");
    assert_eq!(f.running(), 0, "nothing was started on a PC that was asleep");
    f.settings().asleep = false;
    let st = playing.await.unwrap().expect("it started once the PC answered");
    assert_eq!((st.title.as_str(), f.running()), ("Space Game", 7));
    assert_eq!(rig.app.start_progress(&adult())["phase"], serde_json::Value::Null, "nothing is on its way any more");
    assert!(rig.app.session(&adult(), &st.id).is_ok());
}

#[tokio::test]
async fn a_pc_that_does_not_wake_in_time_is_given_up_on_with_a_message() {
    let rig = waking(Duration::from_millis(300));
    let f = fake_pc().await;
    let id = rig.paired(&f, &adult()).await.to_string();
    rig.app.hosts(&adult(), &rig.set).await.unwrap();
    f.settings().asleep = true;
    let e = rig.app.play(&adult(), &rig.set, &id, "7", Default::default()).await.expect_err("the PC never woke");
    assert_eq!((e.status, e.flag), (502, Some("wakeTimedOut")));
    assert!(e.message.contains("didn't wake up in time"), "{}", e.message);
    assert_eq!(rig.app.start_progress(&adult())["phase"], serde_json::Value::Null);
    assert!(!rig.app.busy(), "a start that gave up is still counted");
    // Asked again, it wakes and plays.
    f.settings().asleep = false;
    assert!(rig.app.play(&adult(), &rig.set, &id, "7", Default::default()).await.is_ok());
}

#[tokio::test]
async fn a_start_that_is_waiting_for_a_pc_can_be_given_up() {
    let rig = waking(Duration::from_secs(60));
    let f = fake_pc().await;
    let id = rig.paired(&f, &adult()).await.to_string();
    rig.app.hosts(&adult(), &rig.set).await.unwrap();
    f.settings().asleep = true;
    let (app, set, who, host) = (rig.app.clone(), rig.set.clone(), adult(), id.clone());
    let playing = tokio::spawn(async move { app.play(&who, &set, &host, "7", Default::default()).await });
    start_is(&rig, &adult(), "waking").await;
    assert_eq!(rig.app.start_cancel(&adult2()).await["cancelled"], false, "someone else's");
    assert_eq!(rig.app.start_cancel(&adult()).await["cancelled"], true);
    let e = playing.await.unwrap().expect_err("it was given up");
    assert_eq!((e.status, e.flag), (409, Some("cancelled")));
    assert_eq!(rig.app.start_cancel(&adult()).await["cancelled"], false, "nothing is left to give up");
    // And at once, a start can follow.
    f.settings().asleep = false;
    assert!(rig.app.play(&adult(), &rig.set, &id, "7", Default::default()).await.is_ok());
}

#[tokio::test]
async fn a_pc_that_cannot_be_woken_says_so_at_once() {
    let rig = waking(Duration::from_secs(60));
    let f = fake_pc().await;
    // It won't name its hardware address, so there is nothing to send a wake-up signal to.
    f.settings().mac = "00:00:00:00:00:00".into();
    let id = rig.paired(&f, &adult()).await;
    rig.app.hosts(&adult(), &rig.set).await.unwrap();
    f.settings().asleep = true;
    assert_eq!(rig.app.store.host_of("2", id).unwrap().mac, "");
    let e = rig.app.play(&adult(), &rig.set, &id.to_string(), "7", Default::default()).await.expect_err("asleep");
    assert_eq!((e.status, e.flag), (502, None));
    assert!(e.message.contains("didn't answer"), "{}", e.message);
}

#[tokio::test]
async fn pairing_can_be_cancelled_and_reported() {
    let rig = Rig::new();
    let f = fake_pc().await;
    let h = rig.add(&f, &adult()).await;
    let id = h.id.to_string();
    assert_eq!(rig.app.pair_status(&adult(), &rig.set, &id).unwrap().state, "none");
    let p = rig.app.start_pair(&adult(), &rig.set, &id).await.unwrap();
    let again = rig.app.start_pair(&adult(), &rig.set, &id).await.unwrap();
    assert_eq!(p.pin, again.pin, "one pairing at a time per PC");
    assert!(rig.app.busy(), "waiting for a PIN is work");
    rig.app.pair_cancel(&adult(), &rig.set, &id).unwrap();
    for _ in 0..200 {
        if rig.app.pair_status(&adult(), &rig.set, &id).unwrap().state == "failed" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let s = rig.app.pair_status(&adult(), &rig.set, &id).unwrap();
    assert_eq!((s.state.as_str(), s.message.as_str(), s.pin.as_str()), ("failed", "Pairing was cancelled.", ""));
    assert!(!rig.app.busy());
}

#[tokio::test]
async fn game_pictures_are_kept() {
    let rig = Rig::new();
    let f = fake_pc().await;
    let id = rig.paired(&f, &adult()).await;
    let first = rig.app.apps(&adult(), &rig.set, &id.to_string(), false).await.unwrap();
    let asked = f.assets();
    assert!(asked > 0, "no pictures asked for");
    // Age the cached list. A machine up for less than that (a fresh Windows runner) cannot go back so
    // far, and then there is nothing to check.
    let Some(aged) = rig.app.st().apps.get(&id).and_then(|c| c.0.checked_sub(crate::app::APPS_LIFE * 2)) else {
        return;
    };
    rig.app.st().apps.get_mut(&id).unwrap().0 = aged;
    let again = rig.app.apps(&adult(), &rig.set, &id.to_string(), false).await.unwrap();
    assert_eq!(f.assets(), asked, "the pictures were asked for again");
    assert_eq!(first, again);
    rig.app.apps(&adult(), &rig.set, &id.to_string(), true).await.unwrap();
    assert!(f.assets() > asked, "a fresh list didn't read the pictures again");
    // The pictures of what a PC no longer lists go.
    f.settings().apps.retain(|a| a.id == 7);
    let list = rig.app.apps(&adult(), &rig.set, &id.to_string(), true).await.unwrap();
    assert_eq!(list.len(), 1);
    let files = std::fs::read_dir(rig.dir.path().join("art")).unwrap().count();
    assert_eq!(files, 1, "old pictures stayed");
}

// ------------------------------------------------------------------ streams

#[tokio::test]
async fn streams_through_the_library() {
    let rig = Rig::new();
    let f = fake_pc().await;
    let id = rig.paired(&f, &adult()).await;
    let play = |app: &str, who: Who| {
        let (app_, set, a) = (rig.app.clone(), rig.set.clone(), app.to_owned());
        async move { app_.play(&who, &set, &id.to_string(), &a, Default::default()).await }
    };
    let q = crate::play::PlayRequest { width: 99999, height: 1, fps: 100_000, bitrate: 1 };
    let st = rig.app.play(&adult(), &rig.set, &id.to_string(), "7", q).await.unwrap();
    assert!(!st.id.is_empty() && st.title == "Space Game", "{st:?}");
    assert_eq!(f.running(), 7);
    assert!(f.last_launch().contains("mode=3840x360x120"), "sent {}", f.last_launch());
    let cfg = rig.host.configs.lock().unwrap()[0].clone();
    assert_eq!((cfg.width, cfg.height, cfg.fps, cfg.bitrate_kbps), (3840, 360, 120, 1000));
    assert_eq!(cfg.packet_size, 1392, "a PC on the home network");
    assert!(rig.app.busy(), "not busy while streaming");
    assert!(cfg.ri_key != [0; 16] && cfg.ri_iv != [0; 16], "the input key was never made");
    // Nobody else reaches it.
    for r in [
        rig.app.session(&adult2(), &st.id).map(drop),
        rig.app.webrtc(&adult2(), &st.id, "x").await.map(drop),
        rig.app.end(&adult2(), &st.id, false).await.map(drop),
    ] {
        assert_eq!(code(r), 404, "by another account");
    }
    assert_eq!(rig.app.session(&adult(), &st.id).unwrap().id, st.id);
    assert_eq!(code(rig.app.webrtc(&adult(), &st.id, "not an offer").await), 502, "a bad offer");
    assert_eq!(code(rig.app.webrtc(&adult(), &st.id, &"x".repeat(300 << 10)).await), 400, "an offer too big");
    // Playing again replaces the last stream.
    let second = play("7", adult()).await.unwrap();
    assert_ne!(second.id, st.id);
    assert_eq!(code(rig.app.session(&adult(), &st.id).map(drop)), 404, "the first stream is gone");
    let other = f.settings().apps[1].id.to_string();
    assert_eq!(code(play(&other, adult()).await), 409, "another game while one runs");
    assert_eq!(code(play("12345", adult()).await), 404, "no such app");
    assert_eq!(code(play("x", adult()).await), 400, "a bad app");
    let ended = rig.app.end(&adult(), &second.id, true).await.unwrap();
    assert_eq!(ended["ok"], true);
    assert_eq!(f.running(), 0, "the game is still running");
    assert!(!rig.app.busy());
}

#[tokio::test]
async fn as_many_streams_as_the_setting_says() {
    let rig = Rig::new();
    let f = fake_pc().await;
    let ida = rig.paired(&f, &adult()).await.to_string();
    let idb = rig.paired(&f, &adult2()).await.to_string();
    let set = Settings { max_streams: 1, ..rig.set.clone() };
    rig.app.play(&adult(), &set, &ida, "7", Default::default()).await.unwrap();
    // The fake PC runs one game at a time, so a second person is refused by the limit first.
    assert_eq!(code(rig.app.play(&adult2(), &set, &idb, "7", Default::default()).await), 503);
    // The same person replaces their own.
    rig.app.play(&adult(), &set, &ida, "7", Default::default()).await.unwrap();
    assert_eq!(rig.app.st().sessions.len(), 1);
}

#[test]
fn only_a_pc_on_the_internet_is_remote() {
    use crate::streams::is_remote;
    assert!(is_remote("8.8.8.8"));
    assert!(!is_remote("192.168.1.2") && !is_remote("fd00::1") && !is_remote("127.0.0.1") && !is_remote("not an address"));
}

#[tokio::test]
async fn removing_a_pc_ends_its_streams() {
    let rig = Rig::new();
    let f = fake_pc().await;
    let id = rig.paired(&f, &adult()).await;
    let st = rig.app.play(&adult(), &rig.set, &id.to_string(), "7", Default::default()).await.unwrap();
    rig.app.remove(&adult(), &rig.set, &id.to_string()).await.unwrap();
    for _ in 0..100 {
        if rig.app.session(&adult(), &st.id).is_err() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(code(rig.app.session(&adult(), &st.id).map(drop)), 404);
    assert!(rig.host.stopped.load(Ordering::SeqCst));
}

#[test]
fn an_id_of_any_text_makes_a_safe_name_of_its_own() {
    use crate::app::folder_of;
    let ids = ["2", "../../etc", "a/b\\c", "CON", "é ü", "2 ", &"x".repeat(128)];
    let names: std::collections::BTreeSet<_> = ids.iter().map(|i| folder_of(i)).collect();
    assert_eq!(names.len(), ids.len(), "each its own");
    assert!(names.iter().all(|n| n.len() == 33 && n.bytes().all(|b| b.is_ascii_alphanumeric())), "{names:?}");
}

#[tokio::test]
async fn an_account_that_goes_takes_its_streams() {
    let rig = Rig::new();
    let f = fake_pc().await;
    let id = rig.paired(&f, &adult()).await;
    let st = rig.app.play(&adult(), &rig.set, &id.to_string(), "7", Default::default()).await.unwrap();
    rig.app.forget_user("2");
    for _ in 0..100 {
        if rig.app.session(&adult(), &st.id).is_err() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(code(rig.app.session(&adult(), &st.id).map(drop)), 404);
    assert!(rig.app.hosts(&adult(), &rig.set).await.unwrap().is_empty());
    assert!(!rig.dir.path().join("identities").join(crate::app::folder_of("2")).exists());
}

#[test]
fn the_session_address_is_rebuilt() {
    use crate::play::{clean_session_url as clean, resolve_allowed};
    assert_eq!(clean("rtspenc://10.0.0.9:48010", "192.168.1.2").unwrap(), "rtspenc://192.168.1.2:48010");
    assert_eq!(clean("rtsp://[fd00::1]:48010", "fd00::1").unwrap(), "rtsp://[fd00::1]:48010");
    assert_eq!(clean("rtsp://x:48010/", "192.168.1.2").unwrap(), "rtsp://192.168.1.2:48010");
    for bad in [
        "",
        "http://x:48010",
        "rtsp://x",
        "rtsp://x:22",
        "rtsp://x:99999",
        "rtsp://x:48010/../..",
        "rtsp://x:48010?y=1",
        "file:///etc/passwd",
        "rtsp://x:48010\nHost: evil",
        "rtsp://x:",
        "rtsp://x:480100",
    ] {
        assert!(clean(bad, "192.168.1.2").is_err(), "{bad:?} became {:?}", clean(bad, "192.168.1.2"));
    }
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        use wittycouch_gamestream::Policy;
        assert!(
            resolve_allowed("169.254.169.254", Policy { allow_public: true, ..Policy::default() }).await.is_err(),
            "the metadata address"
        );
        assert!(resolve_allowed("8.8.8.8", Policy::default()).await.is_err(), "the internet, when it isn't allowed");
        assert_eq!(resolve_allowed("192.168.1.2", Policy::default()).await.unwrap(), "192.168.1.2");
    });
}

#[test]
fn play_requests_are_kept_to_their_ranges() {
    use crate::play::PlayRequest as P;
    let c = P::default().clean();
    assert_eq!((c.width, c.height, c.fps, c.bitrate), (1920, 1080, 60, 20_000));
    let c = P { width: 99999, height: 1, fps: 100_000, bitrate: 1 }.clean();
    assert_eq!((c.width, c.height, c.fps, c.bitrate), (3840, 360, 120, 1000));
    let c = P { width: 641, height: 721, fps: 1, bitrate: 999_999 }.clean();
    assert_eq!((c.width, c.height, c.fps, c.bitrate), (640, 720, 24, 150_000), "sizes are even");
    let c = P { width: -5, height: -5, fps: -5, bitrate: -5 }.clean();
    assert_eq!((c.width, c.height, c.fps, c.bitrate), (640, 360, 24, 1000));
}

#[test]
fn a_device_gets_its_own_play_defaults_until_the_person_chooses() {
    use crate::play::{PlayRequest as P, bitrate_for};
    use witty::module::{Device, DeviceKind::*, DevicePlatform::*};
    let at = |kind, platform| Some(Device { kind, platform });
    let plan = |r: P, d: Option<&Device>| {
        let c = r.for_device(d).clean();
        (c.width, c.height, c.fps, c.bitrate)
    };
    let tv = at(Tv, Tvos);
    let box_ = at(Tv, Androidtv);
    let phone = at(Phone, Ios);
    let tablet = at(Tablet, Android);
    assert_eq!(plan(P::default(), tv.as_ref()), (1920, 1080, 60, 20_000), "a TV");
    assert_eq!(plan(P::default(), box_.as_ref()), (1920, 1080, 60, 20_000), "a TV box");
    assert_eq!(plan(P::default(), phone.as_ref()), (1280, 720, 60, 10_000), "a phone");
    assert_eq!(plan(P::default(), tablet.as_ref()), (1920, 1080, 60, 20_000), "a tablet");
    assert_eq!(plan(P::default(), None), (1920, 1080, 60, 20_000), "no device: the general default");
    // What the person chose is kept, and the bitrate follows it.
    let chosen = P { width: 2560, height: 1440, fps: 120, bitrate: 0 };
    assert_eq!(plan(chosen, phone.as_ref()), (2560, 1440, 120, 60_000));
    assert_eq!(plan(P { bitrate: 5000, ..P::default() }, phone.as_ref()), (1280, 720, 60, 5000));
    assert_eq!(plan(P { fps: 30, ..P::default() }, tv.as_ref()), (1920, 1080, 30, 14_000));
    assert_eq!((bitrate_for(2160, 60), bitrate_for(720, 30), bitrate_for(1080, 90)), (80_000, 7000, 30_000));
}

#[tokio::test]
async fn with_no_udp_grant_a_game_does_not_play_in_the_page_and_says_why() {
    use crate::{settings::Settings, sources};
    let f = fake_pc().await;
    let rig = Rig::new();
    let u = adult();
    let id = rig.paired(&f, &u).await;
    let none = Settings { media_port: None, ..rig.set.clone() };
    let req = witty::module::SourceRequest { params: [("host".to_owned(), serde_json::json!(id))].into(), ..none_req() };
    let games = |rows: Vec<std::collections::BTreeMap<String, serde_json::Value>>| {
        rows.into_iter().filter(|r| r["id"].as_str().is_some_and(|i| i.starts_with("app-"))).collect::<Vec<_>>()
    };
    // The ways to play: with no UDP grant no game opens the player, and the other ways stay.
    let rows = games(rig.app.rows(&u, &none, sources::APPS, &req).await);
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|r| r.get("route").is_none() && r["subtitle"].as_str().is_some_and(|t| t.contains("Moonlight"))), "{rows:?}");
    // With a grant they open the player.
    let rows = games(rig.app.rows(&u, &rig.set, sources::APPS, &req).await);
    assert!(rows.iter().all(|r| r.get("route").is_some()), "{rows:?}");
    // Starting one anyway is refused with a problem that says what to do.
    let e = rig.app.play(&u, &none, &id.to_string(), "7", Default::default()).await.expect_err("refused");
    assert_eq!(e.status, 409);
    let body = e.body();
    assert_eq!(body["code"], "udp-not-granted");
    assert_eq!(body["title"], "Playing in the page isn't allowed on this server");
    assert_eq!(body["detail"], "It needs UDP port 46800 (46801 for game rigs).");
    assert_eq!(body["fix"], "The server's owner can allow it in the module's permissions.");
    // A grant lets it start.
    assert!(rig.app.play(&u, &rig.set, &id.to_string(), "7", Default::default()).await.is_ok());
}

#[test]
fn each_persons_play_settings_are_read_from_their_own_and_held_to_their_limits() {
    use crate::{play::PlayRequest as P, settings::Settings};
    use serde_json::json;
    use witty::module::{Device, DeviceKind::*, DevicePlatform::*};
    let host = |person: &[(&str, serde_json::Value)]| witty::host::Settings {
        values: Default::default(),
        person: person.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect(),
        ..Default::default()
    };
    let phone = Some(Device { kind: Phone, platform: Ios });
    // The numbers a play would use for a request that says nothing.
    let plan = |h: &witty::host::Settings, d: Option<&Device>| {
        let c = P::default().or_chosen(Settings::from_host(h).chosen).for_device(d).clean();
        (c.width, c.height, c.fps, c.bitrate)
    };
    // Until a person has chosen, the device's own defaults hold.
    assert_eq!(plan(&host(&[]), phone.as_ref()), (1280, 720, 60, 10_000));
    assert_eq!(plan(&host(&[]), None), (1920, 1080, 60, 20_000));
    // A person's own choice wins over the device, and what they left out stays the device's.
    let mine = host(&[("playHeight", json!(1440)), ("playFrameRate", json!(120)), ("playBitrate", json!(60_000))]);
    assert_eq!(plan(&mine, phone.as_ref()), (2560, 1440, 120, 60_000));
    let some = host(&[("playHeight", json!(2160))]);
    assert_eq!(plan(&some, phone.as_ref()), (3840, 2160, 60, 80_000), "the bitrate follows the size chosen");
    // Another person has their own.
    assert_eq!(plan(&host(&[("playFrameRate", json!(30))]), None), (1920, 1080, 30, 14_000));
    assert_eq!(plan(&mine, None), (2560, 1440, 120, 60_000));
    // What a play request says itself beats the saved choice.
    let c = P { width: 1280, height: 720, fps: 0, bitrate: 0 }.or_chosen(Settings::from_host(&mine).chosen).for_device(None).clean();
    assert_eq!((c.width, c.height, c.fps, c.bitrate), (1280, 720, 120, 60_000));
    // Limits: a value outside what the setting allows is no choice at all, and the request's own are clamped.
    let bad = host(&[("playHeight", json!(99)), ("playFrameRate", json!(61)), ("playBitrate", json!(1))]);
    assert_eq!(Settings::from_host(&bad).chosen, P::default());
    assert_eq!(plan(&bad, phone.as_ref()), (1280, 720, 60, 10_000));
    let huge = host(&[("playBitrate", json!(999_999_999)), ("playHeight", json!("1080"))]);
    assert_eq!(Settings::from_host(&huge).chosen, P::default());
    let c = P { bitrate: 999_999, ..P::default() }.or_chosen(Settings::from_host(&mine).chosen).clean();
    assert_eq!(c.bitrate, 150_000);
    // The administrator's settings are read as before.
    assert_eq!(Settings::from_host(&host(&[])).max_streams, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_persons_games_are_shared_with_them_alone_and_stay_when_the_pc_is_quiet() {
    let rig = Rig::new();
    let pc = fake_pc().await;
    rig.paired(&pc, &adult()).await;
    let shared = rig.app.shared_games(&adult(), &rig.set).await;
    assert_eq!(shared["pcs"], 1);
    let games = shared["games"].as_array().unwrap();
    assert!(!games.is_empty());
    assert!(games.iter().all(|g| g["title"] != "Desktop" && g["page"] == "wittycouch-play"));
    // Another person's PCs, and a profile that may not use this, give nothing.
    assert_eq!(rig.app.shared_games(&admin(), &rig.set).await, serde_json::json!({ "games": [], "pcs": 0 }));
    assert_eq!(rig.app.shared_games(&kid(), &rig.set).await, serde_json::json!({ "games": [], "pcs": 0 }));
    // Its picture, by the id the list gave.
    if let Some(id) = games.iter().find_map(|g| g["cover"].as_str()) {
        assert!(rig.app.shared_art(&adult(), &rig.set, id).await.unwrap()["type"].as_str().unwrap().starts_with("image/"));
        assert_eq!(code(rig.app.shared_art(&admin(), &rig.set, id).await), 404);
    }
}
