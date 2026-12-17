// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
#![allow(missing_docs)]

//! Runs against a real server, when one is named:
//!
//! `WITTYCOUCH_REAL=127.0.0.1 WITTYCOUCH_USER=name WITTYCOUCH_PASS=secret cargo test --test real -- --ignored`
//!
//! It pairs a new identity, which stays on that PC's list of devices afterwards. Without
//! `WITTYCOUCH_REAL` it does nothing.

use std::sync::Arc;
use std::time::Duration;

use wittycouch_gamestream::{CancelToken, Client, DEVICE_NAME, Error, Identity, cert_fingerprint, new_pin};

/// Someone at the PC: waits for a device to appear, and types the PIN through the web interface.
async fn type_pin(c: &Client, user: &str, pass: &str, pin: &str, name: &str) -> Result<(), String> {
    // Nothing is pinned yet, so this takes the certificate the web interface of the PC under
    // test shows. It is the tester's own PC.
    let web = Client::new(c.address()).with_pinned_cert(c.peek_web_cert().await.map_err(|e| e.to_string())?);
    for _ in 0..200 {
        match web.submit_pin(user, pass, pin, name).await {
            Err(Error::NoPending) => tokio::time::sleep(Duration::from_millis(100)).await,
            other => return other.map_err(|e| e.to_string()),
        }
    }
    Err("nobody was waiting".into())
}

#[tokio::test]
#[ignore = "needs a real server: set WITTYCOUCH_REAL"]
async fn real_server() {
    let Ok(addr) = std::env::var("WITTYCOUCH_REAL") else { return };
    let (user, pass) = (std::env::var("WITTYCOUCH_USER").unwrap_or_default(), std::env::var("WITTYCOUCH_PASS").unwrap_or_default());
    let id = Arc::new(Identity::new().unwrap());
    let mut c = Client::new(addr.clone()).with_identity(id);
    let hello = c.hello().await.unwrap();
    eprintln!("hello: {hello:?}");

    let pin = new_pin();
    let cancel = CancelToken::new();
    let (paired, typed) = tokio::join!(c.pair_within(&pin, Duration::from_secs(60), &cancel), async {
        let r = type_pin(&c, &user, &pass, &pin, DEVICE_NAME).await;
        if r.is_err() {
            cancel.cancel(); // nobody is going to type it, so don't wait
        }
        r
    });
    let cert = paired.unwrap_or_else(|e| panic!("pair: {e} (typing: {typed:?})"));
    typed.unwrap();
    c.set_pinned_cert(cert.clone());
    eprintln!("pinned {}", cert_fingerprint(&cert));
    let info = c.status().await.unwrap();
    assert_eq!(info.uuid, hello.uuid, "different PC?");
    let apps = c.apps().await.unwrap();
    assert!(!apps.is_empty(), "no apps");
    for a in &apps {
        let art = c.app_image(a.id).await.map(|(d, e)| (d.len(), e));
        eprintln!("art for {:?}: {art:?}", a.title);
    }
    // A stranger's certificate is refused for real.
    let stranger = Client::new(addr.clone()).with_identity(Arc::new(Identity::new().unwrap())).with_pinned_cert(cert);
    assert_eq!(stranger.apps().await.unwrap_err(), Error::NotPaired);
    // Starting and ending a game.
    let game = apps.last().unwrap();
    let r = c.start_only(game.id).await;
    eprintln!("launch {:?}: {r:?}", game.title);
    if r.is_ok() {
        assert_eq!(c.start_only(game.id).await, Err(Error::Busy));
    }
    c.quit().await.unwrap();
    assert_eq!(c.status().await.unwrap().current_game, 0);
}
