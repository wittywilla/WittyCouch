// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The control client for a game PC that runs a GameStream-compatible server: finding it, pairing
//! with it, listing what it offers and starting it. Written from the protocol, and talks over the
//! network only. The stream itself is another crate's job: what [`Client::launch`] and
//! [`Client::resume`] return (the RTSP address and the input key) is what that crate needs.
//!
//! With the `fake` feature, [`fake`] is a stand-in game PC for tests.

mod address;
mod client;
mod discover;
mod error;
mod http;
mod identity;
mod pair;
mod util;
mod wake;
mod webui;
mod xml;

#[cfg(feature = "fake")]
pub mod fake;

pub use address::{Policy, Reach, check_address, check_address_with, classify, clean_address};
pub use client::{App, Client, DEFAULT_PORT, Info, Launched, StreamOptions};
pub use discover::{Found, MAX_FOUND, discover};
pub use error::{Error, Result};
pub use identity::{DEVICE_NAME, Identity, cert_fingerprint};
pub use pair::{PAIR_TIMEOUT, new_pin, valid_pin};
pub use util::CancelToken;
pub use wake::{WAKE_PORTS, magic_packet, parse_mac, wake};
