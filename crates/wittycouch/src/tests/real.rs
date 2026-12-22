// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The stream against a real game PC, when one is named (COU-048):
//!
//! `WITTYCOUCH_REAL=127.0.0.1 WITTYCOUCH_USER=name WITTYCOUCH_PASS=secret cargo test -p wittycouch real_stream -- --ignored`
//!
//! It pairs a new identity, which stays on that PC's list of devices, starts the last thing the PC
//! offers, waits for video and ends it. Nothing is shown or played here: the frames are only
//! counted. Without `WITTYCOUCH_REAL` it does nothing.

use crate::{
    play::{clean_session_url, resolve_allowed},
    relay::{MediaPlan, Options, Session, Transports, real_launcher},
};
use std::{sync::Arc, time::Duration};
use wittycouch_gamestream::{CancelToken, Client, DEVICE_NAME, Error, Identity, Policy, StreamOptions, new_pin};
use wittycouch_host::StreamConfig;

/// Someone at the PC: waits for the device to appear, and types the PIN through the web page.
async fn type_pin(c: &Client, user: &str, pass: &str, pin: &str) -> Result<(), String> {
    // The tester's own PC, so the certificate its web page shows is taken as it is.
    let web = Client::new(c.address()).with_pinned_cert(c.peek_web_cert().await.map_err(|e| e.to_string())?);
    for _ in 0..200 {
        match web.submit_pin(user, pass, pin, DEVICE_NAME).await {
            Err(Error::NoPending) => tokio::time::sleep(Duration::from_millis(100)).await,
            other => return other.map_err(|e| e.to_string()),
        }
    }
    Err("nobody was waiting".into())
}

#[tokio::test]
#[ignore = "needs a real game PC: set WITTYCOUCH_REAL"]
async fn real_stream() {
    let Ok(address) = std::env::var("WITTYCOUCH_REAL") else { return };
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let mut c = Client::new(address.clone()).with_identity(Arc::new(Identity::new().unwrap()));

    let pin = new_pin();
    let cancel = CancelToken::new();
    let (user, pass) = (var("WITTYCOUCH_USER"), var("WITTYCOUCH_PASS"));
    let (paired, typed) = tokio::join!(c.pair_within(&pin, Duration::from_secs(60), &cancel), async {
        let r = type_pin(&c, &user, &pass, &pin).await;
        if r.is_err() {
            cancel.cancel();
        }
        r
    });
    let cert = paired.unwrap_or_else(|e| panic!("pair: {e} (typing: {typed:?})"));
    c.set_pinned_cert(cert);

    let info = c.status().await.unwrap();
    assert_eq!(info.current_game, 0, "end what's running on the PC first");
    let game = c.apps().await.unwrap().pop().expect("the PC offers something");
    let ip = resolve_allowed(&address, Policy::default()).await.unwrap();
    let mut key = [0u8; 16];
    let mut iv = [0u8; 16];
    getrandom::fill(&mut key).unwrap();
    getrandom::fill(&mut iv).unwrap();
    let o = StreamOptions { app_id: game.id, width: 1280, height: 720, fps: 30, key, iv, ..StreamOptions::default() };
    let launched = c.launch(&o).await.unwrap();

    let mut config = StreamConfig::new(ip.clone(), info.version.clone(), key, iv);
    config.rtsp_url = Some(clean_session_url(&launched.session_url, &ip).unwrap());
    config.codec_modes = u32::try_from(info.codec_modes).unwrap_or(0);
    (config.width, config.height, config.fps, config.bitrate_kbps) = (1280, 720, 30, 5_000);
    let session = Session::start(
        Options {
            config,
            launch: real_launcher(),
            plan: MediaPlan { port: Some(0), public_ip: None, stun: Vec::new(), loopback: true },
            transports: Arc::new(Transports::default()),
            no_viewer_limit: Duration::from_secs(60),
            start_limit: Duration::from_secs(30),
        },
        |_| {},
    )
    .await;

    // The game is ended whatever happens, so a failed run doesn't leave the PC busy.
    let mut frames = 0;
    if let Ok(s) = &session {
        for _ in 0..100 {
            frames = s.counts().0;
            if frames >= 30 || s.ended() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        s.close();
    }
    c.quit().await.unwrap();
    assert!(session.is_ok(), "the stream didn't start: {:?}", session.err());
    assert!(frames > 0, "no video came");
}
