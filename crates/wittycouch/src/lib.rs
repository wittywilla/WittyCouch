// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The parts of WittyCouch that another module (WittyRigs) streams with: the relay that carries a
//! PC's stream to a browser over WebRTC, and the limits and address rules a stream is started with.
//! The module itself is the binary of this crate.

pub mod play;
pub mod relay;
pub mod starts;
