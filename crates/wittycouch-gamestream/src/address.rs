// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Addresses: what may be typed, what kind of place one is, and which may be connected to.

use std::net::{IpAddr, Ipv4Addr};

use crate::error::{Error, Result};

/// What kind of place an address is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reach {
    /// Nothing a computer could be: multicast, link-local, unspecified.
    Unusable,
    /// This machine.
    Loopback,
    /// The home network, or a private overlay network.
    Private,
    /// The internet.
    Public,
}

fn unmap(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

/// Says what kind of place an address is. Link-local addresses count as unusable:
/// 169.254.169.254 is where cloud machines keep their credentials.
pub fn classify(ip: IpAddr) -> Reach {
    match unmap(ip) {
        IpAddr::V4(v) => {
            let o = v.octets();
            if v.is_unspecified() || v.is_multicast() || v.is_link_local() || v == Ipv4Addr::BROADCAST {
                Reach::Unusable
            } else if v.is_loopback() {
                Reach::Loopback
            } else if v.is_private() || (o[0] == 100 && (o[1] & 0xc0) == 0x40) {
                // 100.64.0.0/10 is what private overlay networks hand out.
                Reach::Private
            } else {
                Reach::Public
            }
        }
        IpAddr::V6(v) => {
            let link_local = v.segments()[0] & 0xffc0 == 0xfe80;
            if v.is_unspecified() || v.is_multicast() || link_local {
                Reach::Unusable
            } else if v.is_loopback() {
                Reach::Loopback
            } else if v.segments()[0] & 0xfe00 == 0xfc00 {
                Reach::Private
            } else {
                Reach::Public
            }
        }
    }
}

/// Decides which addresses connections may go to. It is checked when the connection is made,
/// not only when an address is typed, so a name that later resolves somewhere else is caught.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Policy {
    /// The internet may be reached.
    pub allow_public: bool,
    /// The home network and private overlays may not.
    pub deny_private: bool,
    /// This machine may not, which is for admins only.
    pub deny_loopback: bool,
}

impl Policy {
    /// Reports whether a connection may go to `ip`.
    pub fn allow(&self, ip: IpAddr) -> Result<()> {
        let r = classify(ip);
        let b = |s: String| Err(Error::Blocked(s));
        if r == Reach::Loopback && self.deny_loopback {
            return b(format!("{ip} is this machine"));
        }
        if r == Reach::Private && self.deny_private {
            return b(format!("{ip} is on a private network"));
        }
        match r {
            Reach::Loopback | Reach::Private => Ok(()),
            Reach::Public if self.allow_public => Ok(()),
            Reach::Public => b(format!("{ip} is on the internet, not on your network")),
            Reach::Unusable => b(format!("{ip} can't be a computer on your network")),
        }
    }
}

/// Go's `net.SplitHostPort`: `host:port` or `[host]:port`.
fn split_host_port(s: &str) -> Option<(&str, &str)> {
    let (host, port) = if let Some(rest) = s.strip_prefix('[') {
        let end = rest.find(']')?;
        let after = &rest[end + 1..];
        let port = after.strip_prefix(':')?;
        (&rest[..end], port)
    } else {
        let i = s.rfind(':')?;
        let host = &s[..i];
        if host.contains(':') {
            return None;
        }
        (host, &s[i + 1..])
    };
    if host.contains(['[', ']']) || port.contains(['[', ']']) {
        return None;
    }
    Some((host, port))
}

/// Checks an address someone typed: a name or an IP and nothing else, with a port if one
/// follows. There is no scheme, path, user name or anything else that could point a request
/// somewhere unexpected. Returns the host and the port (0 when none was given).
pub fn clean_address(s: &str) -> Result<(String, u16)> {
    let s = s.trim();
    if s.is_empty() || s.len() > 253 {
        return Err(Error::BadAddress);
    }
    let mut host = s;
    let mut port = 0u32;
    if let Some((h, p)) = split_host_port(s) {
        host = h;
        let mut n = 0u32;
        for c in p.chars() {
            if !c.is_ascii_digit() || n > 65535 {
                return Err(Error::BadAddress);
            }
            n = n * 10 + (c as u32 - '0' as u32);
        }
        if !(1..=65535).contains(&n) {
            return Err(Error::BadAddress);
        }
        port = n;
    }
    let host = host.strip_prefix('[').unwrap_or(host);
    let host = host.strip_suffix(']').unwrap_or(host);
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok((ip.to_string(), port as u16));
    }
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 || label.starts_with('-') || label.ends_with('-') {
            return Err(Error::BadAddress);
        }
        if !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(Error::BadAddress);
        }
    }
    // An all-numeric last label is a mistyped IP, and a browser would read it as one.
    let last = host.rsplit('.').next().unwrap_or("");
    if last.chars().all(|c| c.is_ascii_digit()) {
        return Err(Error::BadAddress);
    }
    Ok((host.to_string(), port as u16))
}

/// Resolves a cleaned address and says what kind of place it is, using the system's resolver.
pub async fn check_address(host: &str) -> Result<Reach> {
    check_address_with(host, async |h: &str| {
        let found = tokio::net::lookup_host((h, 0)).await?;
        Ok(found.map(|a| a.ip()).collect())
    })
    .await
}

/// [`check_address`] with the lookup supplied, for tests and for callers with their own resolver.
/// When a name has several addresses, the least safe one decides, as a connection may use any
/// of them.
pub async fn check_address_with(host: &str, lookup: impl AsyncFn(&str) -> std::io::Result<Vec<IpAddr>>) -> Result<Reach> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        let r = classify(ip);
        if r == Reach::Unusable {
            return Err(Error::msg(format!("{host} can't be a computer on your network")));
        }
        return Ok(r);
    }
    let ips = match lookup(host).await {
        Ok(v) if !v.is_empty() => v,
        _ => return Err(Error::msg(format!("Couldn't find a computer called {host} on your network. Try its IP address"))),
    };
    let mut worst = Reach::Loopback;
    for ip in ips {
        match classify(ip) {
            Reach::Unusable => {
                return Err(Error::msg(format!("{host} points at {}, which can't be a computer on your network", unmap(ip))));
            }
            Reach::Public => worst = Reach::Public,
            Reach::Private if worst == Reach::Loopback => worst = Reach::Private,
            _ => {}
        }
    }
    Ok(worst)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn classify_table() {
        use Reach::*;
        let want = [
            ("192.168.1.20", Private),
            ("10.0.0.2", Private),
            ("172.16.0.9", Private),
            ("100.100.1.2", Private),
            ("fd00::1", Private),
            ("127.0.0.1", Loopback),
            ("::1", Loopback),
            ("::ffff:127.0.0.1", Loopback),
            ("::ffff:192.168.0.2", Private),
            ("8.8.8.8", Public),
            ("2606:4700::1", Public),
            ("100.128.0.1", Public),
            ("169.254.169.254", Unusable),
            ("fe80::1", Unusable),
            ("224.0.0.1", Unusable),
            ("0.0.0.0", Unusable),
            ("::", Unusable),
            ("255.255.255.255", Unusable),
            ("ff02::1", Unusable),
            ("::ffff:169.254.169.254", Unusable),
        ];
        for (s, r) in want {
            assert_eq!(classify(ip(s)), r, "{s}");
        }
    }

    #[test]
    fn clean_address_accepts_and_refuses() {
        let good = [
            ("192.168.1.20", "192.168.1.20", 0),
            (" 192.168.1.20:47989 ", "192.168.1.20", 47989),
            ("gaming-pc", "gaming-pc", 0),
            ("gaming-pc.local", "gaming-pc.local", 0),
            ("[fd00::1]:47989", "fd00::1", 47989),
            ("fd00::1", "fd00::1", 0),
            ("PC2:1234", "PC2", 1234),
        ];
        for (i, h, p) in good {
            assert_eq!(clean_address(i), Ok((h.to_string(), p)), "{i:?}");
        }
        let long = "a".repeat(300);
        let bad = [
            "",
            "http://192.168.1.2",
            "192.168.1.2/admin",
            "user@pc",
            "pc?x=1",
            "pc#a",
            "a b",
            "pc:0",
            "pc:99999",
            "pc:abc",
            "-pc",
            "pc-",
            "a..b",
            "fe80::1%eth0",
            "file:///etc/passwd",
            "127.1",
            "2130706433",
            "0x7f.1",
            "pc\nHost: evil",
            &long,
        ];
        for i in bad {
            assert!(clean_address(i).is_err(), "{i:?} was accepted");
        }
    }

    #[tokio::test]
    async fn check_address_picks_the_least_safe() {
        let lookup =
            |ips: &'static [&'static str]| async move |_: &str| -> io::Result<Vec<IpAddr>> { Ok(ips.iter().map(|s| ip(s)).collect()) };
        assert_eq!(check_address_with("pc", lookup(&["192.168.1.2"])).await, Ok(Reach::Private));
        assert_eq!(check_address_with("pc", lookup(&["192.168.1.2", "8.8.8.8"])).await, Ok(Reach::Public));
        assert!(check_address_with("pc", lookup(&["192.168.1.2", "169.254.169.254"])).await.is_err());
        assert!(check_address_with("pc", async |_: &str| Err::<Vec<IpAddr>, _>(io::Error::other("nope"))).await.is_err());
        assert_eq!(check_address("8.8.8.8").await, Ok(Reach::Public));
        assert!(check_address("169.254.169.254").await.is_err());
    }

    #[test]
    fn policy() {
        let p = Policy::default();
        assert!(p.allow(ip("192.168.1.2")).is_ok());
        assert!(matches!(p.allow(ip("93.184.216.34")), Err(Error::Blocked(_))));
        assert!(Policy { allow_public: true, ..p }.allow(ip("93.184.216.34")).is_ok());
        assert!(Policy { deny_private: true, ..p }.allow(ip("10.0.0.1")).is_err());
        assert!(Policy { deny_loopback: true, ..p }.allow(ip("127.0.0.1")).is_err());
        for a in ["169.254.169.254", "224.0.0.251", "0.0.0.0", "::", "fe80::1"] {
            assert!(Policy { allow_public: true, ..p }.allow(ip(a)).is_err(), "{a}");
        }
    }
}
