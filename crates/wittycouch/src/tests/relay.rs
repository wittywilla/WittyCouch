// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The relay: the stream library's events in, a browser's media and input through, with a fake
//! source of events standing where the real library would need a real PC.

use super::{FakeHost, browser::Browser, fake_launcher};
use crate::relay::{
    MediaPlan, Options, Session, Transports, frame,
    input::{self, parse},
};
use std::{
    sync::{Arc, Mutex, atomic::Ordering},
    time::Duration,
};
use wittycouch_host::{Event, Input, StreamConfig};

fn options(host: &Arc<FakeHost>, view_limit: Duration, start_limit: Duration) -> Options {
    Options {
        config: StreamConfig::new("127.0.0.1".to_owned(), "7.1.431.-1".to_owned(), [1; 16], [2; 16]),
        launch: fake_launcher(host),
        plan: MediaPlan { port: Some(0), public_ip: None, stun: Vec::new(), loopback: true },
        transports: Arc::new(Transports::default()),
        no_viewer_limit: view_limit,
        start_limit,
    }
}

async fn session(host: &Arc<FakeHost>) -> (Session, Arc<Mutex<Option<String>>>) {
    let ended = Arc::new(Mutex::new(None));
    let e = ended.clone();
    let s = Session::start(options(host, Duration::from_secs(5), Duration::from_secs(3)), move |why| *e.lock().unwrap() = Some(why))
        .await
        .expect("the stream starts");
    (s, ended)
}

async fn wait_for(what: &str, f: impl Fn() -> bool) {
    for _ in 0..300 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never: {what}");
}

fn pad(i: u8) -> Vec<u8> {
    let mut m = vec![input::CMD_PAD, i, 0, 0xff, 0xff, 0x10, 0, 0, 0, 5, 6];
    m.extend_from_slice(&[1, 0, 2, 0, 3, 0, 4, 0]);
    m
}

#[test]
fn only_input_messages_pass() {
    let ok = |m: &[u8]| parse(m).is_some();
    assert!(ok(&pad(0)) && ok(&pad(3)));
    assert!(!ok(&pad(4)), "a fifth pad");
    assert!(!ok(&pad(0)[..17]) && !ok(&[pad(0), vec![0]].concat()), "a pad of the wrong size");
    assert!(ok(&[input::CMD_MOUSE_MOVE, 1, 0, 2, 0]) && !ok(&[input::CMD_MOUSE_MOVE, 1, 0]));
    assert!(ok(&[input::CMD_MOUSE_BUTTON, 7, 1]) && ok(&[input::CMD_MOUSE_BUTTON, 8, 5]));
    assert!(!ok(&[input::CMD_MOUSE_BUTTON, 9, 1]) && !ok(&[input::CMD_MOUSE_BUTTON, 7, 0]) && !ok(&[input::CMD_MOUSE_BUTTON, 7, 6]));
    assert!(ok(&[input::CMD_KEY, 0x41, 0x80, 3, 0]) && ok(&[input::CMD_KEY, 0x41, 0x80, 4, 2]) && !ok(&[input::CMD_KEY, 0x41, 0x80, 5, 0]));
    assert!(ok(&[input::CMD_SCROLL, 1, 0]) && ok(&[input::CMD_HSCROLL, 1, 0]) && !ok(&[input::CMD_SCROLL, 1]));
    assert!(ok(&[input::CMD_IDR]) && !ok(&[input::CMD_IDR, 0]));
    assert!(ok(&[input::CMD_MOUSE_POSITION, 1, 0, 2, 0, 3, 0, 4, 0]) && !ok(&[input::CMD_MOUSE_POSITION, 1, 0]));
    let mut text = vec![input::CMD_TEXT];
    text.extend_from_slice("héllo".as_bytes());
    assert!(ok(&text) && !ok(&[input::CMD_TEXT]) && !ok(&[input::CMD_TEXT, 0xff, 0xfe]));
    assert!(!ok(&[input::CMD_TEXT].iter().chain(&[b'a'; 257]).copied().collect::<Vec<_>>()), "text past its limit");
    for kind in [0u8, 1, 64, 71, 75, 255] {
        assert!(!ok(&[kind, 0, 0, 0, 0]), "kind {kind}");
    }
    assert!(!ok(&[]));
    assert_eq!(
        parse(&pad(2)),
        Some(Input::Controller(wittycouch_host::ControllerState {
            controller: 2,
            active_mask: -1,
            buttons: 0x10,
            left_trigger: 5,
            right_trigger: 6,
            left_x: 1,
            left_y: 2,
            right_x: 3,
            right_y: 4,
        }))
    );
}

#[tokio::test]
async fn the_stream_starts_and_ends() {
    let host = Arc::new(FakeHost::default());
    let (s, ended) = session(&host).await;
    assert_eq!(host.configs.lock().unwrap().len(), 1);
    wait_for("the size", || s.info().width == 1280 && s.info().fps == 60).await;
    assert!(!s.ended());
    s.close();
    wait_for("the end", || ended.lock().unwrap().is_some()).await;
    assert!(s.ended() && host.stopped.load(Ordering::SeqCst), "the library wasn't told to stop");
    assert!(s.offer("v=0").await.is_err(), "an offer after the end");
    s.close();
}

#[tokio::test]
async fn the_stream_fails_in_words() {
    let host = Arc::new(FakeHost::default());
    *host.start_with.lock().unwrap() = Some(Event::Failed { stage: wittycouch_host::Stage::RtspHandshake, code: -1 });
    let e = Session::start(options(&host, Duration::from_secs(5), Duration::from_secs(3)), |_| {}).await.err().expect("a refusal");
    assert!(e.contains("RtspHandshake") || e.contains("Rtsp") || e.contains("handshake") && e.contains("-1"), "{e}");
    let silent = Arc::new(FakeHost::default());
    silent.silent.store(true, Ordering::SeqCst);
    let t = std::time::Instant::now();
    let e = Session::start(options(&silent, Duration::from_secs(5), Duration::from_millis(300)), |_| {}).await.err().expect("a refusal");
    assert!(t.elapsed() < Duration::from_secs(2) && e.contains("start"), "{e} after {:?}", t.elapsed());
    assert!(silent.stopped.load(Ordering::SeqCst), "a stream that never began was left running");
    // The library ending before it began.
    let gone = Arc::new(FakeHost::default());
    gone.silent.store(true, Ordering::SeqCst);
    let g = gone.clone();
    let start =
        tokio::spawn(async move { Session::start(options(&g, Duration::from_secs(5), Duration::from_secs(3)), |_| {}).await.err() });
    wait_for("the stream to be asked for", || gone.events.lock().unwrap().is_some()).await;
    gone.events.lock().unwrap().take();
    assert!(start.await.unwrap().is_some());
}

#[tokio::test]
async fn a_viewer_gets_media_and_sends_input() {
    let host = Arc::new(FakeHost::default());
    let (s, _) = session(&host).await;
    wait_for("the picture's size", || s.info().fps != 0).await;
    let mut b = Browser::new().await;
    let answer = s.offer(&b.offer).await.expect("an answer");
    assert!(answer.contains("m=video") && answer.contains("H264") && answer.contains("opus"), "{answer}");
    b.answered(&answer);
    b.until("a connection", |s| s.connected).await;
    b.until("the hello", |s| s.control.iter().any(|c| c.contains(r#""type":"video""#) && c.contains("1280"))).await;
    // The first picture after connecting must be a key frame, which the PC is asked for.
    wait_for("a key frame request", || host.inputs().contains(&Input::RequestKeyFrame)).await;
    host.say(frame(&[0, 0, 0, 1, 9, 0x10], false, 10));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(b.seen.lock().unwrap().video.is_empty(), "a delta frame before a key frame was passed on");
    for n in 0..5u32 {
        host.say(frame(&[0, 0, 0, 1, 0x65, 1, 2, 3, 4], n == 0, 3000 * (n + 1)));
        host.say(Event::Audio(wittycouch_host::Bytes::from_static(&[0xfc, 0xff, 0xfe])));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    b.until("video", |s| !s.video.is_empty()).await;
    b.until("sound", |s| !s.audio.is_empty()).await;
    assert!(s.counts().0 >= 5);
    // What the PC says goes to the page.
    host.say(Event::Rumble { controller: 1, low: 100, high: 200 });
    host.say(Event::PoorStatus(true));
    b.until("rumble and status", |s| {
        s.control.iter().any(|c| c.contains("rumble") && c.contains(r#""low":100"#))
            && s.control.iter().any(|c| c.contains(r#""poor":true"#))
    })
    .await;
    // What the page does goes to the PC; what isn't input does not.
    b.send.send(pad(1)).unwrap();
    b.send.send(vec![200, 1, 2, 3]).unwrap();
    b.send.send(vec![input::CMD_MOUSE_MOVE, 5, 0, 6, 0]).unwrap();
    wait_for("input", || host.inputs().iter().any(|i| matches!(i, Input::MouseMove { dx: 5, dy: 6 }))).await;
    let got = host.inputs();
    assert!(got.iter().any(|i| matches!(i, Input::Controller(c) if c.controller == 1)));
    assert_eq!(got.iter().filter(|i| matches!(i, Input::Controller(_) | Input::MouseMove { .. })).count(), 2, "{got:?}");
    // The key frame request is throttled.
    let before = host.inputs().iter().filter(|i| **i == Input::RequestKeyFrame).count();
    for _ in 0..20 {
        b.send.send(vec![input::CMD_IDR]).unwrap();
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    let after = host.inputs().iter().filter(|i| **i == Input::RequestKeyFrame).count();
    assert!(after - before <= 1, "{} key frames asked for at once", after - before);
    // The PC ends it.
    host.say(Event::Terminated { reason: 7 });
    b.until("the end said", |s| s.control.iter().any(|c| c.contains("terminated") && c.contains('7'))).await;
    s.close();
}

#[tokio::test]
async fn closing_ends_a_stream_the_library_stopped_reading() {
    let host = Arc::new(FakeHost::default());
    let (s, ended) = session(&host).await;
    // The library's side goes away while the stream is open: it ends.
    host.events.lock().unwrap().take();
    wait_for("the end", || ended.lock().unwrap().is_some()).await;
    assert!(s.ended());
}

#[tokio::test]
async fn a_stream_nobody_watches_ends() {
    let host = Arc::new(FakeHost::default());
    let ended = Arc::new(Mutex::new(None));
    let e = ended.clone();
    let s = Session::start(options(&host, Duration::from_millis(300), Duration::from_secs(3)), move |w| *e.lock().unwrap() = Some(w))
        .await
        .unwrap();
    wait_for("the end", || ended.lock().unwrap().is_some()).await;
    assert!(s.ended() && ended.lock().unwrap().as_deref().unwrap().contains("watch"), "{:?}", ended.lock().unwrap());
}

#[tokio::test]
async fn a_new_viewer_takes_over() {
    let host = Arc::new(FakeHost::default());
    let (s, _) = session(&host).await;
    let mut first = Browser::new().await;
    let a = s.offer(&first.offer).await.unwrap();
    first.answered(&a);
    first.until("a connection", |s| s.connected).await;
    let mut second = Browser::new().await;
    let a = s.offer(&second.offer).await.unwrap();
    second.answered(&a);
    second.until("a connection", |s| s.connected).await;
    host.say(frame(&[0, 0, 0, 1, 0x65, 1, 2, 3], true, 3000));
    second.until("video", |s| !s.video.is_empty()).await;
    s.close();
}

#[test]
fn stun_is_spoken_exactly() {
    use crate::relay::stun::{binding_request, is_stun, parse_response, request_for, server_name};
    let tx = [7u8; 12];
    let req = binding_request(&tx);
    assert!(is_stun(&req) && req[..2] == [0, 1] && req[4..8] == [0x21, 0x12, 0xa4, 0x42] && req[8..] == tx);
    assert!(!is_stun(&[0; 10]) && !is_stun(&[0x80; 40]), "DTLS or short data");
    assert_eq!(request_for(&req), None, "a request with no user name");
    // A success response with an XOR-mapped address 192.0.2.1:32853.
    let mut r = vec![1, 1, 0, 12, 0x21, 0x12, 0xa4, 0x42];
    r.extend_from_slice(&tx);
    r.extend_from_slice(&[0, 0x20, 0, 8, 0, 1]);
    r.extend_from_slice(&(32853u16 ^ 0x2112).to_be_bytes());
    r.extend_from_slice(&[192 ^ 0x21, 0x12, 2 ^ 0xa4, 1 ^ 0x42]);
    assert_eq!(parse_response(&r, &tx).map(|a| a.to_string()).as_deref(), Some("192.0.2.1:32853"));
    assert_eq!(parse_response(&r, &[8; 12]), None, "an answer to another question");
    assert_eq!(parse_response(&r[..30], &tx), None);
    assert_eq!(server_name("stun:a.example:3478"), "a.example:3478");
    assert_eq!(server_name("a.example"), "a.example:3478");
}

#[test]
fn media_candidates_follow_the_plan() {
    use crate::relay::MediaPlan;
    use witty::host::{
        Grant, Grants, PortRange, PortRangeProtocol,
        PortRangeProtocol::{Tcp, Udp},
    };
    let grant = |capability: &str, granted: bool, ports: &[(PortRangeProtocol, i64, i64)]| Grant {
        capability: capability.into(),
        granted,
        ports: ports.iter().map(|&(protocol, from, to)| PortRange { protocol, from, to }).collect(),
        ..Grant::default()
    };
    let lan = "network.listen.lan";
    let port = |g: &Grants| g.port(lan, Udp);
    assert_eq!(port(&Grants::default()), None, "no grant: no UDP");
    assert_eq!(
        port(&Grants { grants: vec![grant(lan, true, &[(Tcp, 5000, 5000), (Udp, 40000, 40003)])] }),
        Some(40000),
        "the granted port"
    );
    assert_eq!(port(&Grants { grants: vec![grant(lan, false, &[(Udp, 40000, 40000)])] }), None, "refused");
    assert_eq!(port(&Grants { grants: vec![grant("network", true, &[(Udp, 40000, 40000)])] }), None, "not the stream's grant");
    assert_eq!(port(&Grants { grants: vec![grant(lan, true, &[(Tcp, 5000, 5000)])] }), None, "a TCP grant is no UDP grant");
    let plan = MediaPlan { port: Some(0), public_ip: "203.0.113.9".parse().ok(), stun: Vec::new(), loopback: true };
    let c = crate::relay::net::candidates(&plan, 4000, &[]);
    assert!(c.iter().any(|(a, b)| a.to_string() == "203.0.113.9:4000" && b.is_none()), "{c:?}");
    assert!(c.iter().any(|(a, _)| a.ip().is_loopback()), "loopback is for tests");
    let none = crate::relay::net::candidates(&MediaPlan { loopback: false, ..plan }, 4000, &[]);
    assert!(none.iter().all(|(a, _)| !a.ip().is_loopback()));
}

/// A STUN server on this machine that answers each binding request with the sender's own address,
/// as one on the internet does, so the module's side is run over real UDP.
async fn local_stun() -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let s = tokio::net::UdpSocket::bind("127.0.0.1:0").await.expect("a socket");
    let at = s.local_addr().expect("an address");
    let task = tokio::spawn(async move {
        let mut buf = [0u8; 512];
        while let Ok((n, from)) = s.recv_from(&mut buf).await {
            if n < 20 || !crate::relay::stun::is_stun(&buf[..n]) {
                continue;
            }
            let std::net::SocketAddr::V4(v4) = from else { continue };
            let mut r = vec![1, 1, 0, 12, 0x21, 0x12, 0xa4, 0x42];
            r.extend_from_slice(&buf[8..20]);
            r.extend_from_slice(&[0, 0x20, 0, 8, 0, 1]);
            r.extend_from_slice(&(v4.port() ^ 0x2112).to_be_bytes());
            for (b, c) in v4.ip().octets().iter().zip([0x21, 0x12, 0xa4, 0x42]) {
                r.push(b ^ c);
            }
            let _ = s.send_to(&r, from).await;
        }
    });
    (at, task)
}

#[tokio::test]
async fn a_stun_server_is_asked_and_its_answer_becomes_a_candidate() {
    let (server, task) = local_stun().await;
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.expect("a socket");
    let mine = socket.local_addr().expect("an address");
    let name = format!("stun:{server}");
    let seen = crate::relay::stun::reflexive(&socket, &name).await;
    assert_eq!(seen, Some(mine), "the server says where the request came from");
    // That address joins the candidates, with this machine's own as its base.
    let plan = crate::relay::MediaPlan { port: Some(0), public_ip: None, stun: vec![name], loopback: true };
    let c = crate::relay::net::candidates(&plan, mine.port(), &[seen.expect("an address")]);
    assert!(c.iter().any(|(a, _)| *a == mine), "{c:?}");
    // A server that never answers gives up rather than stopping the stream.
    let silent = tokio::net::UdpSocket::bind("127.0.0.1:0").await.expect("a socket");
    let none = crate::relay::stun::reflexive(&socket, &format!("stun:{}", silent.local_addr().expect("an address"))).await;
    assert_eq!(none, None);
    task.abort();
}

#[test]
fn the_public_address_and_stun_servers_are_the_administrators_to_set() {
    use crate::settings::Settings;
    use serde_json::json;
    let v = |p: &str, s: &str| -> Settings {
        Settings::from_values(&[("publicIp".to_owned(), json!(p)), ("stun".to_owned(), json!(s))].into())
    };
    let s = v("  203.0.113.9 ", "stun:a.example:3478, b.example  c.example:19302");
    assert_eq!(s.public_ip, "203.0.113.9");
    assert_eq!(s.stun_servers(), ["stun:a.example:3478", "b.example", "c.example:19302"]);
    let none = v("", "");
    assert!(none.public_ip.is_empty() && none.stun_servers().is_empty(), "empty: nothing leaves the network");
    // Both are in the settings file the server draws for administrators, empty by default.
    let file: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../settings.json")).expect("settings.json"),
    )
    .expect("JSON");
    for k in ["publicIp", "stun"] {
        assert_eq!(file["properties"][k]["default"], "", "{k}");
        assert_eq!(file["properties"][k]["type"], "string", "{k}");
    }
}

#[tokio::test]
async fn with_no_udp_grant_streams_use_tcp_only_and_bind_no_udp_socket() {
    use crate::{relay::net::TCP_ONLY_PORT, settings::Settings};
    use witty::host::{
        Grant, Grants, PortRange,
        PortRangeProtocol::{Tcp, Udp},
    };
    let lan = "network.listen.lan";
    let granted =
        |ports: Vec<PortRange>| Grants { grants: vec![Grant { capability: lan.into(), granted: true, ports, ..Grant::default() }] };
    let range = |protocol, p| PortRange { protocol, from: p, to: p };
    let rig = super::Rig::new();
    let plan_for = |g: &Grants| rig.app.media_plan(&Settings { media_port: g.port(lan, Udp), ..rig.set.clone() });
    // A UDP grant is the plan's port, and a socket is bound there.
    let udp = plan_for(&granted(vec![range(Tcp, 5000), range(Udp, 40000)]));
    assert_eq!(udp.port, Some(40000));
    assert!(udp.udp());
    // No grant, the wrong capability and a TCP-only grant are all the same: TCP only.
    let wrong =
        Grants { grants: vec![Grant { capability: "network".into(), granted: true, ports: vec![range(Udp, 40000)], ..Grant::default() }] };
    for g in [Grants::default(), wrong, granted(vec![range(Tcp, 5000)])] {
        let plan = plan_for(&g);
        assert_eq!(plan.port, None, "{g:?}");
        assert!(!plan.udp());
        let (tx, _rx) = tokio::sync::mpsc::channel(1);
        let lease = Transports::default().open(&plan, tx).await.expect("a lease");
        assert!(lease.socket.is_none(), "no UDP socket is bound");
        assert_eq!(lease.port, TCP_ONLY_PORT);
        assert!(lease.srflx.is_empty(), "STUN is asked over UDP");
    }
    // A browser's offer is answered with TCP candidates only.
    struct NoHooks;
    impl crate::relay::rtc::Hooks for NoHooks {
        fn input(&self, _: &[u8]) {}
        fn key_frame(&self) {}
        fn connected(&self, _: bool) {}
    }
    let offer = Browser::new().await.offer;
    let hooks: Arc<dyn crate::relay::rtc::Hooks> = Arc::new(NoHooks);
    let plan = plan_for(&Grants::default());
    let v = crate::relay::rtc::start(&offer, &plan, &Transports::default(), hooks, None).await.expect("answered");
    let lines: Vec<&str> = v.answer.lines().filter(|l| l.starts_with("a=candidate:")).collect();
    assert!(!lines.is_empty() && lines.iter().all(|l| l.to_lowercase().contains(" tcp ")), "{lines:?}");
}
