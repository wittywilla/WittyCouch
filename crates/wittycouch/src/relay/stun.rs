// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The little of STUN (RFC 8489) this needs: asking a server what address a UDP socket looks like
//! from outside, so a player away from home can be told it, and reading who a binding request is
//! for, so one UDP port can serve several streams.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use tokio::net::UdpSocket;

const COOKIE: u32 = 0x2112_A442;
const BINDING_REQUEST: u16 = 0x0001;
const BINDING_SUCCESS: u16 = 0x0101;
const ATTR_MAPPED: u16 = 0x0001;
const ATTR_USERNAME: u16 = 0x0006;
const ATTR_XOR_MAPPED: u16 = 0x0020;

/// Whether a datagram looks like a STUN message: its first two bits are zero and it carries the cookie.
pub fn is_stun(b: &[u8]) -> bool {
    b.len() >= 20 && b[0] & 0xC0 == 0 && b[4..8] == COOKIE.to_be_bytes()
}

/// Walks a message's attributes, as (type, value).
fn attributes(b: &[u8]) -> Vec<(u16, &[u8])> {
    let mut out = Vec::new();
    if !is_stun(b) {
        return out;
    }
    let len = usize::from(u16::from_be_bytes([b[2], b[3]])).min(b.len() - 20);
    let body = &b[20..20 + len];
    let mut i = 0;
    while i + 4 <= body.len() {
        let kind = u16::from_be_bytes([body[i], body[i + 1]]);
        let n = usize::from(u16::from_be_bytes([body[i + 2], body[i + 3]]));
        let end = i + 4 + n;
        if end > body.len() {
            break;
        }
        out.push((kind, &body[i + 4..end]));
        i = (end + 3) & !3;
    }
    out
}

/// The local user fragment a binding request from a browser is for (the part of USERNAME before `:`).
pub fn request_for(b: &[u8]) -> Option<String> {
    if !is_stun(b) || u16::from_be_bytes([b[0], b[1]]) != BINDING_REQUEST {
        return None;
    }
    let (_, name) = attributes(b).into_iter().find(|(k, _)| *k == ATTR_USERNAME)?;
    let name = std::str::from_utf8(name).ok()?;
    name.split_once(':').map(|(local, _)| local.to_owned())
}

fn address(value: &[u8], xor: bool, txid: &[u8; 12]) -> Option<SocketAddr> {
    if value.len() < 8 {
        return None;
    }
    let mut port = u16::from_be_bytes([value[2], value[3]]);
    if xor {
        port ^= (COOKIE >> 16) as u16;
    }
    match value[1] {
        1 => {
            let mut a: [u8; 4] = value[4..8].try_into().ok()?;
            if xor {
                for (x, c) in a.iter_mut().zip(COOKIE.to_be_bytes()) {
                    *x ^= c;
                }
            }
            Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(a)), port))
        }
        2 if value.len() >= 20 => {
            let mut a: [u8; 16] = value[4..20].try_into().ok()?;
            if xor {
                let mut mask = [0u8; 16];
                mask[..4].copy_from_slice(&COOKIE.to_be_bytes());
                mask[4..].copy_from_slice(txid);
                for (x, m) in a.iter_mut().zip(mask) {
                    *x ^= m;
                }
            }
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(a)), port))
        }
        _ => None,
    }
}

/// The address a success response from a server says the request came from.
pub fn parse_response(b: &[u8], txid: &[u8; 12]) -> Option<SocketAddr> {
    if !is_stun(b) || u16::from_be_bytes([b[0], b[1]]) != BINDING_SUCCESS || b[8..20] != txid[..] {
        return None;
    }
    let attrs = attributes(b);
    attrs
        .iter()
        .find(|(k, _)| *k == ATTR_XOR_MAPPED)
        .and_then(|(_, v)| address(v, true, txid))
        .or_else(|| attrs.iter().find(|(k, _)| *k == ATTR_MAPPED).and_then(|(_, v)| address(v, false, txid)))
}

/// A binding request with a transaction id.
pub fn binding_request(txid: &[u8; 12]) -> [u8; 20] {
    let mut m = [0u8; 20];
    m[..2].copy_from_slice(&BINDING_REQUEST.to_be_bytes());
    m[4..8].copy_from_slice(&COOKIE.to_be_bytes());
    m[8..].copy_from_slice(txid);
    m
}

/// Where a STUN server setting points: `stun:host:port`, `host:port` or `host`.
pub fn server_name(s: &str) -> String {
    let s = s.trim().trim_start_matches("stun:").trim_start_matches("stuns:").trim_start_matches("//");
    let s = s.split('?').next().unwrap_or(s);
    if s.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) { s.to_owned() } else { format!("{s}:3478") }
}

/// Asks a STUN server what address this socket has from outside. Nothing else may be reading the
/// socket meanwhile. Gives up after two seconds.
pub async fn reflexive(socket: &UdpSocket, server: &str) -> Option<SocketAddr> {
    let target = tokio::net::lookup_host(server_name(server)).await.ok()?.find(|a| a.is_ipv4())?;
    let mut txid = [0u8; 12];
    getrandom::fill(&mut txid).ok()?;
    let ask = binding_request(&txid);
    let attempt = async {
        let mut buf = [0u8; 512];
        for _ in 0..3 {
            socket.send_to(&ask, target).await.ok()?;
            let wait = tokio::time::timeout(Duration::from_millis(600), async {
                loop {
                    let (n, from) = socket.recv_from(&mut buf).await.ok()?;
                    if from == target
                        && let Some(a) = parse_response(&buf[..n], &txid)
                    {
                        return Some(a);
                    }
                }
            })
            .await;
            if let Ok(found) = wait {
                return found;
            }
        }
        None
    };
    tokio::time::timeout(Duration::from_secs(2), attempt).await.ok().flatten()
}
