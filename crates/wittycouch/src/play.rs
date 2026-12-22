// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a device asks of a stream, kept to what is sensible, and where a stream may connect.

use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr};
use witty::module::{Device, DeviceKind};
use wittycouch_gamestream::{Error, Policy};

/// What a device wants. A person's request ends up deciding what an encoder on someone's PC does,
/// so every number is held to a range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub struct PlayRequest {
    /// Picture width in pixels, 640 to 3840 (1920 when left out).
    #[serde(default)]
    pub width: i64,
    /// Picture height, 360 to 2160 (1080).
    #[serde(default)]
    pub height: i64,
    /// Frames a second, 24 to 120 (60).
    #[serde(default)]
    pub fps: i64,
    /// Bitrate in kbps, 1000 to 150000 (20000).
    #[serde(default)]
    pub bitrate: i64,
}

/// The request body's size limit.
pub const MAX_PLAY_BODY: usize = 4096;

impl PlayRequest {
    /// Puts every number in its range, and the picture's size on even numbers, as encoders need.
    pub fn clean(self) -> Clean {
        fn clamp(v: i64, lo: i64, hi: i64, def: i64) -> i64 {
            if v == 0 { def } else { v.clamp(lo, hi) }
        }
        let even = |v: i64| u32::try_from(v & !1).unwrap_or(2);
        Clean {
            width: even(clamp(self.width, 640, 3840, 1920)),
            height: even(clamp(self.height, 360, 2160, 1080)),
            fps: u32::try_from(clamp(self.fps, 24, 120, 60)).unwrap_or(60),
            bitrate: u32::try_from(clamp(self.bitrate, 1000, 150_000, 20_000)).unwrap_or(20_000),
        }
    }
}

/// The bitrate in kbps that suits a picture of this height at this rate: 10, 20, 40 or 80 Mbps for
/// 720, 1080, 1440 or 2160 lines at 60 frames a second, less below 60 and more above.
pub fn bitrate_for(height: i64, fps: i64) -> i64 {
    let base = match height {
        h if h >= 2160 => 80_000,
        h if h >= 1440 => 40_000,
        h if h >= 1080 => 20_000,
        _ => 10_000,
    };
    match fps {
        f if f > 60 => base * 3 / 2,
        f if f < 60 => base * 7 / 10,
        _ => base,
    }
}

/// The picture heights a person may choose.
pub const HEIGHTS: [i64; 4] = [720, 1080, 1440, 2160];
/// The frame rates a person may choose.
pub const RATES: [i64; 4] = [30, 60, 90, 120];
/// The bitrate a person may choose, in kbps.
pub const BITRATE: std::ops::RangeInclusive<i64> = 2000..=150_000;

/// A picture width for a height at 16:9, on an even number.
fn width_for(height: i64) -> i64 {
    (height * 16 / 9) & !1
}

impl PlayRequest {
    /// What a person chose for themselves (`playHeight`, `playFrameRate` and `playBitrate` in
    /// settings.json, each theirs alone), as a request that leaves out what they haven't chosen
    /// (a 0). A value outside what the page offers is not a choice: the server holds the same
    /// limits as the setting's schema, and goes on to the device's own default.
    #[must_use]
    pub fn chosen(s: &witty::host::Settings) -> PlayRequest {
        let int = |key: &str| s.get(key).and_then(serde_json::Value::as_i64);
        let height = int("playHeight").filter(|h| HEIGHTS.contains(h)).unwrap_or(0);
        PlayRequest {
            width: 0,
            height,
            fps: int("playFrameRate").filter(|f| RATES.contains(f)).unwrap_or(0),
            bitrate: int("playBitrate").filter(|b| BITRATE.contains(b)).unwrap_or(0),
        }
    }

    /// This request, with what it leaves out (a 0) taken from the person's own choice.
    #[must_use]
    pub fn or_chosen(mut self, chosen: PlayRequest) -> PlayRequest {
        if self.width == 0 && self.height == 0 {
            (self.width, self.height) = (0, chosen.height);
        }
        if self.fps == 0 {
            self.fps = chosen.fps;
        }
        if self.bitrate == 0 {
            self.bitrate = chosen.bitrate;
        }
        self
    }
}

impl PlayRequest {
    /// What the calling device would play at (this port's own choice, not carried over from Go,
    /// which had the page pick one size for every device), for what the person left out (a 0): a phone 720p at 60
    /// frames on less bitrate, a TV and every other device the general 1080p at 60, and a call with
    /// no app behind it (none) the same general default.
    /// What the person chose is kept. The bitrate follows the size and rate that were settled.
    #[must_use]
    pub fn for_device(mut self, device: Option<&Device>) -> PlayRequest {
        let (width, height) = match device {
            Some(Device { kind: DeviceKind::Phone, .. }) => (1280, 720),
            // A TV, any other device, or none.
            _ => (1920, 1080),
        };
        if self.width == 0 && self.height == 0 {
            (self.width, self.height) = (width, height);
        } else if self.width == 0 {
            self.width = width_for(self.height);
        }
        if self.fps == 0 {
            self.fps = 60;
        }
        if self.bitrate == 0 {
            self.bitrate = bitrate_for(if self.height == 0 { 1080 } else { self.height }, self.fps);
        }
        self
    }
}

/// A [`PlayRequest`] in its ranges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clean {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Frames a second.
    pub fps: u32,
    /// kbps.
    pub bitrate: u32,
}

/// Rebuilds where the stream connects from what the PC said. The stream connects where this says,
/// and a far end has no business naming somewhere else: only its scheme and port are used, with the
/// address already checked.
pub fn clean_session_url(raw: &str, ip: &str) -> Result<String, Error> {
    let bad = || Error::msg("the PC gave a stream address that doesn't look right");
    let (scheme, rest) = raw.split_once("://").ok_or_else(bad)?;
    if scheme != "rtsp" && scheme != "rtspenc" {
        return Err(bad());
    }
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains('/') {
        return Err(bad());
    }
    let (_, port) = rest.rsplit_once(':').ok_or_else(bad)?;
    if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let port: u32 = port.parse().map_err(|_| bad())?;
    if !(1024..=65535).contains(&port) {
        return Err(bad());
    }
    let ip: IpAddr = ip.parse().map_err(|_| bad())?;
    Ok(format!("{scheme}://{}", SocketAddr::new(ip, u16::try_from(port).map_err(|_| bad())?)))
}

/// Turns an address into the IP the stream should connect to, which is checked here as it connects
/// where it is told.
pub async fn resolve_allowed(address: &str, policy: Policy) -> Result<String, Error> {
    if let Ok(ip) = address.parse::<IpAddr>() {
        policy.allow(ip)?;
        return Ok(ip.to_string());
    }
    let ips: Vec<IpAddr> = tokio::net::lookup_host((address, 0)).await.map_err(|_| Error::NoAnswer)?.map(|a| a.ip()).collect();
    if ips.is_empty() {
        return Err(Error::NoAnswer);
    }
    for ip in &ips {
        policy.allow(*ip)?;
    }
    Ok(unmap(ips[0]).to_string())
}

fn unmap(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}
