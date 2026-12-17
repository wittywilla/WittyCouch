// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
#![allow(dead_code, missing_docs)]

use std::sync::Arc;
use std::time::Duration;

use wittycouch_gamestream::fake::Sunshine;
use wittycouch_gamestream::{CancelToken, Client, Error, Identity};

pub async fn start_fake() -> Sunshine {
    Sunshine::start().await.expect("the fake starts")
}

pub fn rig_for(s: &Sunshine) -> Client {
    Client::new("127.0.0.1").with_port(s.port()).with_identity(Arc::new(Identity::new().expect("an identity")))
}

/// Runs pairing with a person typing `typed` into the PC.
pub async fn pair(s: &Sunshine, c: &Client, pin: &str, typed: &str) -> Result<Vec<u8>, Error> {
    let typing = async {
        if s.wait_for_pairing(Duration::from_secs(5)).await {
            s.type_pin(typed);
        }
    };
    let cancel = CancelToken::new();
    let (r, ()) = tokio::join!(c.pair_within(pin, Duration::from_secs(10), &cancel), typing);
    r
}

pub async fn paired() -> (Sunshine, Client) {
    let s = start_fake().await;
    let mut c = rig_for(&s);
    let cert = pair(&s, &c, "1234", "1234").await.expect("pairs");
    c.set_pinned_cert(cert);
    (s, c)
}
