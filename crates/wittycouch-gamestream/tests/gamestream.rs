// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
#![allow(missing_docs)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use wittycouch_gamestream::fake::App;
use wittycouch_gamestream::{CancelToken, Client, Error, Identity, Policy, StreamOptions, cert_fingerprint, new_pin, valid_pin};

#[tokio::test]
async fn pairing() {
    let s = start_fake().await;
    let mut c = rig_for(&s);
    let cert = pair(&s, &c, "1234", "1234").await.unwrap();
    assert!(s.is_paired(&c.identity().unwrap().cert_pem), "the PC didn't record this server");
    assert_eq!(cert_fingerprint(&cert), cert_fingerprint(s.cert_pem()), "the pinned certificate isn't the PC's");
    c.set_pinned_cert(cert);
    let info = c.status().await.unwrap();
    let want = s.settings().clone();
    assert_eq!((info.mac, info.name, info.uuid), (want.mac, want.name, want.uuid));
}

#[tokio::test]
async fn wrong_pin() {
    let s = start_fake().await;
    let c = rig_for(&s);
    assert_eq!(pair(&s, &c, "1234", "9999").await, Err(Error::WrongPin));
    assert!(!s.is_paired(&c.identity().unwrap().cert_pem), "a wrong PIN paired");
}

#[tokio::test]
async fn imposter_in_pairing() {
    let s = start_fake().await;
    s.settings().wrong_cert_in_pairing = true;
    let c = rig_for(&s);
    assert_eq!(pair(&s, &c, "1234", "1234").await, Err(Error::Imposter));
    assert!(!s.is_paired(&c.identity().unwrap().cert_pem), "it paired with an imposter");
}

#[tokio::test]
async fn pc_that_doesnt_know_the_pin() {
    let s = start_fake().await;
    s.settings().wrong_hash = true;
    let c = rig_for(&s);
    assert_eq!(pair(&s, &c, "1234", "1234").await, Err(Error::WrongPin));
}

#[tokio::test]
async fn pair_nobody_types() {
    let s = start_fake().await;
    s.settings().hold_pair_for = Duration::from_millis(200);
    let c = rig_for(&s);
    assert_eq!(c.pair("1234", &CancelToken::new()).await, Err(Error::PairTimedOut));
    // And when our own time runs out first.
    s.settings().hold_pair_for = Duration::from_secs(60);
    let c = rig_for(&s);
    assert_eq!(c.pair_within("1234", Duration::from_millis(300), &CancelToken::new()).await, Err(Error::PairTimedOut));
}

#[tokio::test]
async fn pair_cancelled() {
    let s = start_fake().await;
    let c = rig_for(&s);
    let cancel = CancelToken::new();
    let stop = cancel.clone();
    let canceller = async {
        assert!(s.wait_for_pairing(Duration::from_secs(5)).await);
        stop.cancel();
    };
    let (r, ()) = tokio::join!(c.pair("1234", &cancel), canceller);
    assert_eq!(r, Err(Error::Cancelled));
    assert!(!s.is_paired(&c.identity().unwrap().cert_pem));
}

#[tokio::test]
async fn pair_twice_at_once_is_refused() {
    let s = start_fake().await;
    let c = rig_for(&s);
    let (c2, cancel) = (c.clone(), CancelToken::new());
    let first = tokio::spawn({
        let cancel = cancel.clone();
        async move { c2.pair("1234", &cancel).await }
    });
    assert!(s.wait_for_pairing(Duration::from_secs(5)).await);
    assert_eq!(c.pair("1234", &CancelToken::new()).await, Err(Error::AlreadyPairing));
    cancel.cancel();
    assert_eq!(first.await.unwrap(), Err(Error::Cancelled));
}

#[tokio::test]
async fn pair_old_host() {
    let s = start_fake().await;
    s.settings().version = "3.20.0.1".into();
    let c = rig_for(&s);
    assert_eq!(c.pair("1234", &CancelToken::new()).await, Err(Error::TooOld));
}

#[tokio::test]
async fn bad_pins_never_leave() {
    let s = start_fake().await;
    let c = rig_for(&s);
    for pin in ["", "123", "12345", "12a4", "١٢٣٤"] {
        assert_eq!(c.pair(pin, &CancelToken::new()).await, Err(Error::WrongPin), "pin {pin:?}");
    }
    for _ in 0..200 {
        assert!(valid_pin(&new_pin()));
    }
}

#[tokio::test]
async fn apps_and_art() {
    let (s, c) = paired().await;
    s.settings().apps.push(App::new(55, "Tom & <Jerry>"));
    let apps = c.apps().await.unwrap();
    assert_eq!(apps.len(), 4);
    assert_eq!(apps[0].title, "Desktop");
    assert_eq!(apps[3].title, "Tom & <Jerry>");
    let (data, ext) = c.app_image(7).await.unwrap();
    assert!(ext == ".png" && !data.is_empty());
    s.settings().not_image = true;
    assert_eq!(c.app_image(7).await.unwrap_err(), Error::BadAnswer, "a script was taken for art");
    {
        let mut st = s.settings();
        st.not_image = false;
        st.huge_image = true;
    }
    assert_eq!(c.app_image(7).await.unwrap_err(), Error::BadAnswer, "huge art");
    assert!(s.assets() >= 3);
}

#[tokio::test]
async fn launch_and_quit() {
    let (s, c) = paired().await;
    c.start_only(7).await.unwrap();
    assert_eq!(s.running(), 7);
    assert_eq!(c.start_only(7).await, Err(Error::Busy));
    let info = c.status().await.unwrap();
    assert_eq!(info.current_game, 7);
    assert!(info.busy());
    c.quit().await.unwrap();
    assert_eq!(s.running(), 0);
    assert!(matches!(c.start_only(12345).await, Err(Error::Status { code: 404, .. })));
    assert_eq!(s.counts(), (1, 1));
}

#[tokio::test]
async fn launch_and_resume_give_the_session() {
    let (s, c) = paired().await;
    let o = StreamOptions {
        app_id: 7,
        width: 1280,
        height: 720,
        fps: 60,
        key: [1; 16],
        iv: [0xff, 0xff, 0xff, 0xfe, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        local_audio: true,
    };
    assert_eq!(o.key_id(), -2);
    let l = c.launch(&o).await.unwrap();
    assert_eq!(l.session_url, format!("rtsp://127.0.0.1:{}", u32::from(s.port()) + 21));
    assert_eq!((l.key, l.iv), (o.key, o.iv));
    let q = s.last_launch();
    for want in [
        "appid=7",
        "mode=1280x720x60",
        "rikey=01010101010101010101010101010101",
        "rikeyid=-2",
        "localAudioPlayMode=1",
        "sops=0",
        "corever=1",
    ] {
        assert!(q.contains(want), "{want} missing from {q}");
    }
    assert_eq!(c.resume(&o).await.unwrap().session_url, l.session_url);
    c.quit().await.unwrap();
    assert!(matches!(c.resume(&o).await, Err(Error::Status { code: 503, .. })));
}

#[tokio::test]
async fn pinning() {
    let (_s, c) = paired().await;
    // Another PC (or someone on the network) answering at the same address.
    let other = start_fake().await;
    let mut impostor = Client::new("127.0.0.1").with_port(other.port()).with_identity(c.identity().unwrap().clone());
    impostor.set_pinned_cert(c.pinned_cert().to_vec());
    assert_eq!(impostor.status().await.unwrap_err(), Error::CertChanged, "a different certificate was accepted");
    assert_eq!(impostor.apps().await.unwrap_err(), Error::CertChanged);
    assert_eq!(
        impostor.submit_pin("admin", "secret", "4321", "").await,
        Err(Error::CertChanged),
        "the PC's sign-in went to a different certificate"
    );
}

#[tokio::test]
async fn unpaired_and_forgotten() {
    let (s, c) = paired().await;
    s.forget();
    assert_eq!(c.apps().await.unwrap_err(), Error::NotPaired, "after being removed from the PC");
    let mut stranger = rig_for(&s);
    stranger.set_pinned_cert(s.cert_pem());
    assert_eq!(stranger.status().await.unwrap_err(), Error::NotPaired);
    let no_cert = rig_for(&s);
    assert_eq!(no_cert.apps().await.unwrap_err(), Error::NotPaired, "no pin at all");
}

#[tokio::test]
async fn failures() {
    let mut s = start_fake().await;
    let c = rig_for(&s);
    s.settings().garbage = true;
    assert_eq!(c.hello().await.unwrap_err(), Error::BadAnswer, "garbage");
    {
        let mut st = s.settings();
        st.garbage = false;
        st.huge = true;
    }
    assert_eq!(c.hello().await.unwrap_err(), Error::BadAnswer, "endless answer");
    s.close().await;
    assert_eq!(c.hello().await.unwrap_err(), Error::Refused, "closed port");
}

#[tokio::test]
async fn policy_stops_connections() {
    // A public address is refused while connecting, before anything is sent.
    let c = Client::new("93.184.216.34");
    assert!(matches!(c.hello().await, Err(Error::Blocked(_))), "public");
    for addr in ["169.254.169.254", "224.0.0.251", "0.0.0.0", "::", "fe80::1"] {
        let c = Client::new(addr).with_policy(Policy { allow_public: true, ..Policy::default() });
        assert!(matches!(c.hello().await, Err(Error::Blocked(_))), "{addr}");
    }
    let s = start_fake().await;
    let c = Client::new("127.0.0.1").with_port(s.port()).with_policy(Policy { deny_loopback: true, ..Policy::default() });
    assert!(matches!(c.hello().await, Err(Error::Blocked(_))));
}

#[tokio::test]
async fn submit_pin() {
    let (s, c) = paired().await;
    assert_eq!(c.submit_pin("admin", "secret", "4321", "").await, Err(Error::NoPending), "nothing waiting");
    s.pending_device("Living Room TV");
    assert_eq!(c.submit_pin("admin", "wrong", "4321", "").await, Err(Error::WebSignIn), "wrong password");
    assert!(c.submit_pin("admin", "secret", "12", "").await.is_err(), "a bad PIN was sent");
    assert_eq!(c.submit_pin("admin", "secret", "1111", "Living Room TV").await, Err(Error::WrongPin), "wrong pin");
    s.pending_device("Living Room TV");
    c.submit_pin("admin", "secret", "4321", "").await.unwrap();
    s.pending_device("A");
    s.pending_device("B");
    assert_eq!(c.submit_pin("admin", "secret", "4321", "").await, Err(Error::ManyWait));
}

#[tokio::test]
async fn identity_kept_and_reused() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().join("rigs");
    let a = Identity::load_or_create(&dir).unwrap();
    let b = Identity::load_or_create(&dir).unwrap();
    assert_eq!(a.id, b.id);
    assert_eq!(a.cert_pem, b.cert_pem, "a new identity was made instead of reusing the old one");
    assert_eq!(a.id.len(), 16);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("client.key")).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "key mode {mode:o}");
    }
    // The whole round: pair with a saved identity, then use it after "restarting".
    let s = start_fake().await;
    let c = Client::new("127.0.0.1").with_port(s.port()).with_identity(Arc::new(a));
    let cert = pair(&s, &c, "1234", "1234").await.unwrap();
    let again = Client::new("127.0.0.1").with_port(s.port()).with_identity(Arc::new(b)).with_pinned_cert(cert);
    again.apps().await.unwrap();
}

#[tokio::test]
async fn real_names_are_resolved_and_checked() {
    let s = start_fake().await;
    // localhost is this machine, which is allowed by default.
    let c = Client::new("localhost").with_port(s.port());
    // Some systems resolve localhost to ::1 first, where the fake isn't: either way it must
    // not be blocked by the policy.
    let r = c.hello().await;
    assert!(!matches!(r, Err(Error::Blocked(_))), "{r:?}");
    let c = Client::new("localhost").with_port(s.port()).with_policy(Policy { deny_loopback: true, ..Policy::default() });
    assert!(matches!(c.hello().await, Err(Error::Blocked(_))));
}

#[test]
fn messages_match_the_old_ones() {
    assert_eq!(Error::WrongPin.to_string(), "That PIN didn't match. Try again, typing the PIN shown here into Sunshine");
    assert_eq!(Error::PairTimedOut.to_string(), "Nobody typed the PIN into Sunshine in time. Start again when you're at the PC");
    assert_eq!(Error::AlreadyPairing.to_string(), "The PC is already pairing with something. Finish or cancel that first");
    assert_eq!(Error::TooOld.to_string(), "This PC is running a game-streaming host that is too old. Install a current Sunshine");
    assert_eq!(Error::Imposter.to_string(), "Something on your network tried to pose as this PC, so pairing was stopped");
    assert_eq!(
        Error::Status { code: 404, message: "Cannot find requested application".into() }.to_string(),
        "Sunshine said: Cannot find requested application (404)"
    );
    assert_eq!(Error::Blocked("1.2.3.4 is this machine".into()).to_string(), "that address isn't allowed: 1.2.3.4 is this machine");
}
