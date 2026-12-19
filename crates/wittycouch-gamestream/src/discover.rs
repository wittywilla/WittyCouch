// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Finding PCs on the home network: the server announces itself over mDNS as `_nvstream._tcp`.
//! Answers come from anything on the network, so what they say is only a place to ask next:
//! nothing is believed until [`Client::hello`](crate::Client::hello) gets a real reply, and only
//! private addresses are kept.

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::address::{Reach, classify};
use crate::client::DEFAULT_PORT;
use crate::util::clip;

const SERVICE: &str = "_nvstream._tcp.local.";

/// The most PCs one search keeps. Answers come from anything on the network, and each one kept is
/// then asked who it is, so a device that names thousands isn't followed.
pub const MAX_FOUND: usize = 32;

/// One PC that answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    /// The name it announced.
    pub name: String,
    /// Its private address.
    pub address: String,
    /// Its base port.
    pub port: u16,
}

/// Adds `f` to what a search found, unless it has as many as `limit`. A PC already found is
/// updated.
pub(crate) fn keep_found(found: &mut BTreeMap<String, Found>, f: Found, limit: usize) {
    if found.contains_key(&f.address) || found.len() < limit {
        found.insert(f.address.clone(), f);
    }
}

/// The question: who offers the service.
pub(crate) fn browse_query() -> Vec<u8> {
    let mut m = vec![0u8; 12];
    m[5] = 1; // one question
    for label in SERVICE.trim_end_matches('.').split('.') {
        m.push(label.len() as u8);
        m.extend_from_slice(label.as_bytes());
    }
    m.push(0);
    m.extend_from_slice(&[0, 12, 0, 1]); // PTR, IN
    m
}

struct Packet<'a>(&'a [u8]);

impl Packet<'_> {
    fn u16(&self, at: usize) -> Option<u16> {
        Some(u16::from_be_bytes([*self.0.get(at)?, *self.0.get(at + 1)?]))
    }

    /// Reads a possibly compressed name at `at`; returns it dotted, with a trailing dot, and where
    /// the name ends in the record that holds it.
    fn name(&self, at: usize) -> Option<(String, usize)> {
        let (mut pos, mut end, mut hops) = (at, None, 0);
        let mut out = String::new();
        loop {
            let len = *self.0.get(pos)? as usize;
            match len & 0xc0 {
                0 => {
                    pos += 1;
                    if len == 0 {
                        break;
                    }
                    out.push_str(&String::from_utf8_lossy(self.0.get(pos..pos + len)?));
                    out.push('.');
                    pos += len;
                    if out.len() > 255 {
                        return None;
                    }
                }
                0xc0 => {
                    let target = ((len & 0x3f) << 8) | *self.0.get(pos + 1)? as usize;
                    end.get_or_insert(pos + 2);
                    hops += 1;
                    if hops > 16 || target >= self.0.len() {
                        return None;
                    }
                    pos = target;
                }
                _ => return None,
            }
        }
        if out.is_empty() {
            out.push('.');
        }
        Some((out, end.unwrap_or(pos)))
    }
}

enum Body {
    Ptr(String),
    Srv { port: u16, target: String },
    A(Ipv4Addr),
    Aaaa(std::net::Ipv6Addr),
    Other,
}

/// Reads every record of a reply; anything malformed makes the whole reply nothing.
fn records(packet: &[u8]) -> Option<Vec<(String, Body)>> {
    let p = Packet(packet);
    let (qd, an, ns, ar) = (p.u16(4)? as usize, p.u16(6)? as usize, p.u16(8)? as usize, p.u16(10)? as usize);
    let mut pos = 12;
    for _ in 0..qd {
        pos = p.name(pos)?.1 + 4;
    }
    let mut out = vec![];
    for _ in 0..(an + ns + ar) {
        let (name, next) = p.name(pos)?;
        let (typ, rdlen) = (p.u16(next)?, p.u16(next + 8)? as usize);
        let data = next + 10;
        if data + rdlen > packet.len() {
            return None;
        }
        let body = match typ {
            12 => Body::Ptr(p.name(data)?.0),
            33 => Body::Srv { port: p.u16(data + 4)?, target: p.name(data + 6)?.0 },
            1 if rdlen == 4 => Body::A(Ipv4Addr::new(packet[data], packet[data + 1], packet[data + 2], packet[data + 3])),
            28 if rdlen == 16 => Body::Aaaa(<[u8; 16]>::try_from(&packet[data..data + 16]).ok()?.into()),
            1 | 28 => return None,
            _ => Body::Other,
        };
        out.push((name.to_lowercase(), body));
        pos = data + rdlen;
    }
    Some(out)
}

/// Reads one mDNS reply into what it says about PCs. An address that doesn't come with the reply
/// is filled in from who sent it, as replies often leave it out.
pub(crate) fn parse_answer(packet: &[u8], from: IpAddr) -> Vec<Found> {
    let Some(all) = records(packet) else { return vec![] };
    let mut addrs: HashMap<&str, Vec<IpAddr>> = HashMap::new();
    let mut srv: HashMap<&str, (u16, &str)> = HashMap::new();
    let mut instances: Vec<&str> = vec![];
    for (name, body) in &all {
        match body {
            Body::Ptr(inst) if name == SERVICE => instances.push(inst),
            Body::Srv { port, target } => {
                srv.insert(name, (*port, target));
            }
            Body::A(a) => addrs.entry(name).or_default().push(IpAddr::V4(*a)),
            Body::Aaaa(a) => addrs.entry(name).or_default().push(IpAddr::V6(*a)),
            _ => {}
        }
    }
    let mut out = vec![];
    for inst in instances {
        let cut = inst.len().saturating_sub(SERVICE.len() + 1);
        let label = if cut > 0 && inst.is_char_boundary(cut) { &inst[..cut] } else { inst };
        let mut f = Found { name: clip(&label.replace("\\ ", " "), 128), address: String::new(), port: DEFAULT_PORT };
        let mut ip = from;
        if let Some((port, target)) = srv.get(inst.to_lowercase().as_str()) {
            if *port != 0 {
                f.port = *port;
            }
            if let Some(a) = addrs.get(target.to_lowercase().as_str()).and_then(|l| l.iter().find(|a| classify(**a) == Reach::Private)) {
                ip = *a;
            }
        }
        if classify(ip) != Reach::Private {
            continue;
        }
        f.address = match ip {
            IpAddr::V6(v) => v.to_ipv4_mapped().map_or(ip, IpAddr::V4),
            v4 => v4,
        }
        .to_string();
        out.push(f);
    }
    out
}

/// The private IPv4 addresses of this machine's networks that can do multicast.
fn local_ipv4s() -> Vec<Ipv4Addr> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback() && !i.is_link_local())
        .filter_map(|i| match i.ip() {
            IpAddr::V4(v) if v.is_private() => Some(v),
            _ => None,
        })
        .collect()
}

fn socket_for(local: Ipv4Addr) -> std::io::Result<UdpSocket> {
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    s.bind(&SocketAddr::V4(SocketAddrV4::new(local, 0)).into())?;
    s.set_multicast_if_v4(&local)?;
    s.set_multicast_ttl_v4(255)?;
    s.set_nonblocking(true)?;
    UdpSocket::from_std(s.into())
}

/// Asks the home network who runs the server, and listens for `wait`, keeping at most `limit`
/// PCs (and never more than [`MAX_FOUND`]). It costs nothing until it is called, and it doesn't
/// keep a socket open afterwards. The result is sorted by name.
pub async fn discover(wait: Duration, limit: usize) -> Vec<Found> {
    let limit = limit.min(MAX_FOUND);
    let query = browse_query();
    let group = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(224, 0, 0, 251), 5353));
    let end = Instant::now() + wait;
    let mut tasks = JoinSet::new();
    for local in local_ipv4s() {
        let Ok(sock) = socket_for(local) else { continue };
        let query = query.clone();
        tasks.spawn(async move {
            let mut got = vec![];
            // Twice, as a single multicast packet is easily lost on Wi-Fi.
            let _ = sock.send_to(&query, group).await;
            let again = Instant::now() + wait / 3;
            let mut sent_again = false;
            let mut buf = vec![0u8; 9000];
            loop {
                let wake = if sent_again { end } else { again.min(end) };
                tokio::select! {
                    r = sock.recv_from(&mut buf) => match r {
                        Ok((n, from)) => got.extend(parse_answer(&buf[..n], from.ip())),
                        Err(_) => break,
                    },
                    () = tokio::time::sleep_until(wake) => {
                        if sent_again || Instant::now() >= end { break }
                        sent_again = true;
                        let _ = sock.send_to(&query, group).await;
                    }
                }
            }
            got
        });
    }
    let mut found = BTreeMap::new();
    while let Some(Ok(list)) = tasks.join_next().await {
        for f in list {
            keep_found(&mut found, f, limit);
        }
    }
    let mut out: Vec<Found> = found.into_values().collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.address.cmp(&b.address)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(s: &str) -> Vec<u8> {
        let mut v = vec![];
        for l in s.trim_end_matches('.').split('.') {
            v.push(l.len() as u8);
            v.extend_from_slice(l.as_bytes());
        }
        v.push(0);
        v
    }

    fn rr(name_: &[u8], typ: u16, data: &[u8]) -> Vec<u8> {
        let mut v = name_.to_vec();
        v.extend_from_slice(&typ.to_be_bytes());
        v.extend_from_slice(&[0, 1, 0, 0, 0, 120]);
        v.extend_from_slice(&(data.len() as u16).to_be_bytes());
        v.extend_from_slice(data);
        v
    }

    fn reply(a_addr: [u8; 4]) -> Vec<u8> {
        let inst = name("Living Room._nvstream._tcp.local.");
        let mut srv = vec![0, 0, 0, 0, 0xbb, 0x80]; // port 48000
        srv.extend(name("rig.local."));
        let mut m = vec![0x00, 0x00, 0x84, 0x00, 0, 0, 0, 1, 0, 0, 0, 2];
        m.extend(rr(&name(SERVICE), 12, &inst));
        m.extend(rr(&inst, 33, &srv));
        m.extend(rr(&name("rig.local."), 1, &a_addr));
        m
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn discovery_parsing() {
        let got = parse_answer(&reply([192, 168, 1, 20]), ip("192.168.1.99"));
        assert_eq!(got, vec![Found { name: "Living Room".into(), address: "192.168.1.20".into(), port: 48000 }]);
        // An answer claiming a public address falls back to who sent it.
        let b = reply([8, 8, 8, 8]);
        let got = parse_answer(&b, ip("192.168.1.99"));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].address, "192.168.1.99");
        // From the internet: dropped.
        assert!(parse_answer(&b, ip("8.8.4.4")).is_empty());
        // Junk: nothing, and no panic.
        for junk in [&[][..], &[1], b"not dns at all, not even close"] {
            assert!(parse_answer(junk, ip("192.168.1.99")).is_empty());
        }
        let q = browse_query();
        assert!(q.len() >= 12);
        assert_eq!(&q[q.len() - 4..], &[0, 12, 0, 1]);
    }

    #[test]
    fn compressed_names_and_loops() {
        // A name that points at itself must not hang.
        let mut m = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        m.extend_from_slice(&[0xc0, 12, 0, 12, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert!(parse_answer(&m, ip("192.168.1.99")).is_empty());
    }

    // Stands in for the fuzzer: every prefix and many mutations of a real reply parse without panicking.
    #[test]
    fn mutations_never_panic() {
        let base = reply([192, 168, 1, 20]);
        for n in 0..base.len() {
            let _ = parse_answer(&base[..n], ip("192.168.1.99"));
        }
        let mut seed = 12345u32;
        for _ in 0..5000 {
            let mut b = base.clone();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let i = (seed >> 8) as usize % b.len();
                b[i] = (seed >> 24) as u8;
            }
            let _ = parse_answer(&b, ip("192.168.1.99"));
        }
    }

    // A device on the network can name as many PCs as fit in its answers; a search keeps so many,
    // and still takes a new answer from one it already has.
    #[test]
    fn a_search_keeps_so_many_pcs() {
        let mut found = BTreeMap::new();
        for i in 0..1000u32 {
            let address = Ipv4Addr::new(10, 0, (i >> 8) as u8, i as u8).to_string();
            keep_found(&mut found, Found { name: "PC".into(), address, port: DEFAULT_PORT }, MAX_FOUND);
        }
        assert_eq!(found.len(), MAX_FOUND);
        let first = Ipv4Addr::new(10, 0, 0, 0).to_string();
        keep_found(&mut found, Found { name: "Renamed".into(), address: first.clone(), port: DEFAULT_PORT }, MAX_FOUND);
        assert_eq!(found[&first].name, "Renamed");
        assert_eq!(found.len(), MAX_FOUND);
    }
}
