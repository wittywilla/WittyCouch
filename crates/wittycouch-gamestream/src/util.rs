// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Small helpers shared by the modules: hex, query strings, random bytes, cancelling.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::Notify;

use crate::error::{Error, Result};

pub(crate) fn hex_encode(b: &[u8]) -> String {
    const D: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push(D[(x >> 4) as usize] as char);
        s.push(D[(x & 15) as usize] as char);
    }
    s
}

pub(crate) fn hex_decode(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if !b.len().is_multiple_of(2) {
        return None;
    }
    let v = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    b.chunks(2).map(|p| Some(v(p[0])? << 4 | v(p[1])?)).collect()
}

pub(crate) fn base64(b: &[u8]) -> String {
    const D: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(D[(n >> 18) as usize & 63] as char);
        s.push(D[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { D[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { D[n as usize & 63] as char } else { '=' });
    }
    s
}

/// Fills a fresh array with random bytes from the system.
pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the operating system has a random source");
    b
}

/// Clips text from another computer: trimmed, at most `n` bytes, still valid UTF-8.
pub(crate) fn clip(s: &str, n: usize) -> String {
    let s = s.trim();
    if s.len() <= n {
        return s.to_string();
    }
    let mut end = n;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// Query values, kept sorted by name like the usual URL encoders do.
#[derive(Debug, Clone, Default)]
pub(crate) struct Query(pub BTreeMap<String, String>);

impl Query {
    pub fn set(&mut self, k: &str, v: impl Into<String>) {
        self.0.insert(k.to_string(), v.into());
    }
    pub fn encode(&self) -> String {
        self.0.iter().map(|(k, v)| format!("{}={}", escape(k), escape(v))).collect::<Vec<_>>().join("&")
    }
}

fn escape(s: &str) -> String {
    let mut o = String::new();
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            b' ' => o.push('+'),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

/// Lets one task stop another's long wait, such as the wait for a PIN.
#[derive(Clone, Default)]
pub struct CancelToken(Arc<CancelInner>);

#[derive(Default)]
struct CancelInner {
    flag: AtomicBool,
    notify: Notify,
}

impl CancelToken {
    /// A token that hasn't been cancelled.
    pub fn new() -> Self {
        Self::default()
    }
    /// Cancels, waking everything waiting on it.
    pub fn cancel(&self) {
        self.0.flag.store(true, Ordering::SeqCst);
        self.0.notify.notify_waiters();
    }
    /// Whether it was cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.0.flag.load(Ordering::SeqCst)
    }
    /// Completes when cancelled.
    pub async fn cancelled(&self) {
        let n = self.0.notify.notified();
        tokio::pin!(n);
        n.as_mut().enable();
        if self.is_cancelled() {
            return;
        }
        n.await;
    }
}

/// How long a call may take and who may stop it: the part of a Go context that matters here.
#[derive(Clone, Default)]
pub(crate) struct Ctx {
    pub deadline: Option<Instant>,
    pub cancel: Option<CancelToken>,
}

impl Ctx {
    /// Tightens the deadline to at most `d` from now.
    pub fn within(&self, d: Duration) -> Ctx {
        let t = Instant::now() + d;
        Ctx { deadline: Some(self.deadline.map_or(t, |x| x.min(t))), cancel: self.cancel.clone() }
    }
    /// Whether the deadline has passed or it was cancelled.
    pub fn done(&self) -> bool {
        self.deadline.is_some_and(|d| Instant::now() >= d) || self.cancel.as_ref().is_some_and(|c| c.is_cancelled())
    }
    /// Runs `f` until it finishes, the deadline passes (no answer) or it is cancelled.
    pub async fn run<T>(&self, f: impl Future<Output = Result<T>>) -> Result<T> {
        let dl = async {
            match self.deadline {
                Some(d) => tokio::time::sleep_until(d.into()).await,
                None => std::future::pending().await,
            }
        };
        let cn = async {
            match &self.cancel {
                Some(c) => c.cancelled().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            r = f => r,
            () = cn => Err(Error::Cancelled),
            () = dl => Err(Error::NoAnswer),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_base64() {
        assert_eq!(hex_encode(&[0, 255, 16]), "00ff10");
        assert_eq!(hex_decode("00FF10"), Some(vec![0, 255, 16]));
        assert_eq!(hex_decode("0"), None);
        assert_eq!(hex_decode("zz"), None);
        assert_eq!(base64(b"admin:secret"), "YWRtaW46c2VjcmV0");
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(base64(b"ab"), "YWI=");
    }

    #[test]
    fn clip_keeps_utf8() {
        assert_eq!(clip("  hi  ", 10), "hi");
        assert_eq!(clip("aéb", 2), "a");
    }

    #[test]
    fn query_is_sorted_and_escaped() {
        let mut q = Query::default();
        q.set("b", "x y");
        q.set("a", "1&2");
        assert_eq!(q.encode(), "a=1%262&b=x+y");
    }
}
