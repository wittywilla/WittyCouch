// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Waking a sleeping PC: the "magic packet" of Wake-on-LAN. The packet has no answer and proves
//! nothing, so anyone on a network can send one; this server only ever sends it for a PC an admin
//! registered, to that PC's own MAC address.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

use crate::address::{Reach, classify};
use crate::error::{Error, Result};

/// The usual port, and the one a PC's router may have forwarded.
pub const WAKE_PORTS: [u16; 2] = [9, 47009];

/// Checks a MAC address. All zeroes is what the PC says when it won't name it, and a group address
/// would wake a whole network.
pub fn parse_mac(s: &str) -> Result<[u8; 6]> {
    let bad = || Error::msg("That doesn't look like a MAC address");
    let sep = if s.contains('-') { '-' } else { ':' };
    let parts: Vec<&str> = s.split(sep).collect();
    if parts.len() != 6 {
        return Err(bad());
    }
    let mut hw = [0u8; 6];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || p.len() > 2 || !p.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        hw[i] = u8::from_str_radix(p, 16).map_err(|_| bad())?;
    }
    if hw[0] & 1 != 0 {
        return Err(Error::msg("That is a group address, not one computer's"));
    }
    if hw == [0; 6] {
        return Err(Error::msg("The PC hasn't told us its MAC address"));
    }
    Ok(hw)
}

/// Six bytes of 0xFF and then the MAC address sixteen times.
pub fn magic_packet(hw: [u8; 6]) -> Vec<u8> {
    let mut p = Vec::with_capacity(102);
    p.extend_from_slice(&[0xff; 6]);
    for _ in 0..16 {
        p.extend_from_slice(&hw);
    }
    p
}

/// Sends the packet to every network this machine is on, and straight to the PC's last known
/// address, which is the only way that crosses to another subnet or a VPN.
pub fn wake(mac: &str, last_address: &str) -> Result<()> {
    let hw = parse_mac(mac)?;
    let mut targets = broadcast_targets();
    if let Ok(ip) = last_address.parse::<IpAddr>()
        && classify(ip) == Reach::Private
    {
        targets.push(ip);
    }
    send_all(&magic_packet(hw), &targets, &WAKE_PORTS)
}

pub(crate) fn send_all(packet: &[u8], targets: &[IpAddr], ports: &[u16]) -> Result<()> {
    let mut sent = 0;
    let mut last: Option<std::io::Error> = None;
    for t in targets {
        for port in ports {
            let bind: SocketAddr =
                if t.is_ipv4() { (Ipv4Addr::UNSPECIFIED, 0).into() } else { (std::net::Ipv6Addr::UNSPECIFIED, 0).into() };
            let r = UdpSocket::bind(bind).and_then(|s| {
                s.set_broadcast(true)?;
                s.send_to(packet, SocketAddr::new(*t, *port))
            });
            match r {
                Ok(_) => sent += 1,
                Err(e) => last = Some(e),
            }
        }
    }
    if sent == 0 {
        return Err(last.map_or_else(|| Error::msg("this machine isn't on any network"), |e| Error::msg(e.to_string())));
    }
    Ok(())
}

/// The broadcast addresses of this machine's private IPv4 networks.
fn broadcast_targets() -> Vec<IpAddr> {
    let mut out: Vec<IpAddr> = vec![];
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        if let if_addrs::IfAddr::V4(v4) = &i.addr
            && !i.is_loopback()
            && v4.ip.is_private()
        {
            let (ip, mask) = (v4.ip.octets(), v4.netmask.octets());
            let b = Ipv4Addr::new(ip[0] | !mask[0], ip[1] | !mask[1], ip[2] | !mask[2], ip[3] | !mask[3]);
            out.push(b.into());
        }
    }
    out.push(Ipv4Addr::BROADCAST.into());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magic_packet_and_macs() {
        let hw = parse_mac("aa:bb:cc:dd:ee:02").unwrap();
        let p = magic_packet(hw);
        assert!(p.len() == 102 && p[0] == 0xff && p[5] == 0xff && p[6] == 0xaa && p[101] == 0x02);
        for bad in ["", "00:00:00:00:00:00", "ff:ff:ff:ff:ff:ff", "01:00:5e:00:00:01", "aa:bb:cc:dd:ee", "aa:bb:cc:dd:ee:ff:00:11", "hello"]
        {
            assert!(parse_mac(bad).is_err(), "{bad:?} accepted");
        }
        assert!(parse_mac("AA-BB-CC-DD-EE-02").is_ok());
        assert!(wake("00:00:00:00:00:00", "").is_err());
    }

    #[test]
    fn wake_sends() {
        let l = UdpSocket::bind("127.0.0.1:0").unwrap();
        l.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
        let port = l.local_addr().unwrap().port();
        let hw = parse_mac("aa:bb:cc:dd:ee:02").unwrap();
        send_all(&magic_packet(hw), &["127.0.0.1".parse().unwrap()], &[port]).unwrap();
        let mut buf = [0u8; 200];
        let (n, _) = l.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], magic_packet(hw).as_slice());
        assert!(WAKE_PORTS == [9, 47009]);
        assert!(send_all(&[0], &[], &[9]).is_err());
    }
}
