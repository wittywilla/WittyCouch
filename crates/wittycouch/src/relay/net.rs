// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The UDP side of a viewer: the socket the browser's media and ICE checks use. The sandbox lets the
//! module bind only the UDP port it was granted, so one socket on it is shared by every stream and
//! sends each datagram to the stream it belongs to.

use super::stun;
use std::{
    collections::HashMap,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::UdpSocket,
    sync::{mpsc, oneshot},
    task::AbortHandle,
};

/// A datagram from a browser.
pub type Datagram = (SocketAddr, Vec<u8>);

/// What a viewer's sockets are to be like.
#[derive(Debug, Clone, Default)]
pub struct MediaPlan {
    /// The UDP port the host granted (`Grants::port("network.listen.lan", Udp)`), or `None` when UDP
    /// isn't allowed: no UDP socket is bound and only TCP candidates are offered. `Some(0)` is any
    /// free port, which only a test asks for.
    pub port: Option<u16>,
    /// An address remote players are told this server has.
    pub public_ip: Option<IpAddr>,
    /// STUN servers for the address seen from outside.
    pub stun: Vec<String>,
    /// Offer this machine's loopback address too, which only a test on one machine needs.
    pub loopback: bool,
}

/// The port a TCP-only candidate carries: with nothing listening, the discard port an active TCP
/// candidate has by convention.
pub const TCP_ONLY_PORT: u16 = 9;

impl MediaPlan {
    /// Whether media may use UDP at all.
    pub fn udp(&self) -> bool {
        self.port.is_some()
    }
}

/// Every address a browser may try, with the port: this machine's, the public one and what STUN said.
/// With no UDP port in the plan they are TCP candidates (see [`MediaPlan::udp`]).
pub fn candidates(plan: &MediaPlan, port: u16, srflx: &[SocketAddr]) -> Vec<(SocketAddr, Option<SocketAddr>)> {
    let mut out: Vec<(SocketAddr, Option<SocketAddr>)> = Vec::new();
    let seen = |a: SocketAddr, base: Option<SocketAddr>, out: &mut Vec<(SocketAddr, Option<SocketAddr>)>| {
        if !out.iter().any(|(x, _)| *x == a) {
            out.push((a, base));
        }
    };
    if let Ok(list) = if_addrs::get_if_addrs() {
        for i in list {
            let ip = i.ip();
            let ok = match ip {
                IpAddr::V4(v4) => !v4.is_unspecified() && !v4.is_link_local() && (plan.loopback || !v4.is_loopback()),
                IpAddr::V6(_) => false,
            };
            if ok {
                seen(SocketAddr::new(ip, port), None, &mut out);
            }
        }
    }
    if plan.loopback {
        seen(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port), None, &mut out);
    }
    if let Some(ip) = plan.public_ip {
        seen(SocketAddr::new(ip, port), None, &mut out);
    }
    for a in srflx {
        let base = out.first().map(|(b, _)| *b);
        seen(*a, base, &mut out);
    }
    out
}

struct MuxState {
    next: u64,
    by_ufrag: HashMap<String, (u64, mpsc::Sender<Datagram>)>,
    by_addr: HashMap<SocketAddr, (u64, mpsc::Sender<Datagram>)>,
    asking: HashMap<[u8; 12], oneshot::Sender<SocketAddr>>,
}

/// One socket on a fixed port, shared by every stream.
pub struct Mux {
    socket: Arc<UdpSocket>,
    port: u16,
    state: Arc<Mutex<MuxState>>,
    task: AbortHandle,
}

impl Drop for Mux {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Mux {
    async fn bind(port: u16) -> io::Result<Arc<Mux>> {
        let socket = Arc::new(UdpSocket::bind(("0.0.0.0", port)).await?);
        let port = socket.local_addr()?.port();
        let state = Arc::new(Mutex::new(MuxState { next: 0, by_ufrag: HashMap::new(), by_addr: HashMap::new(), asking: HashMap::new() }));
        let task = tokio::spawn(demux(socket.clone(), state.clone())).abort_handle();
        Ok(Arc::new(Mux { socket, port, state, task }))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, MuxState> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Asks a STUN server what address this socket has from outside.
    async fn reflexive(&self, server: &str) -> Option<SocketAddr> {
        let target = tokio::net::lookup_host(stun::server_name(server)).await.ok()?.find(SocketAddr::is_ipv4)?;
        let mut txid = [0u8; 12];
        getrandom::fill(&mut txid).ok()?;
        let (tx, mut rx) = oneshot::channel();
        self.state().asking.insert(txid, tx);
        let ask = stun::binding_request(&txid);
        for _ in 0..3 {
            self.socket.send_to(&ask, target).await.ok()?;
            match tokio::time::timeout(Duration::from_millis(600), &mut rx).await {
                Ok(Ok(a)) => return Some(a),
                Ok(Err(_)) => break,
                Err(_) => {}
            }
        }
        self.state().asking.remove(&txid);
        None
    }
}

async fn demux(socket: Arc<UdpSocket>, state: Arc<Mutex<MuxState>>) {
    let mut buf = vec![0u8; 2048];
    loop {
        let Ok((n, from)) = socket.recv_from(&mut buf).await else {
            // A refused send comes back as an error here on some systems; the socket is still fine.
            tokio::time::sleep(Duration::from_millis(5)).await;
            continue;
        };
        let data = &buf[..n];
        let mut s = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let target = if let Some((_, tx)) = s.by_addr.get(&from) {
            Some(tx.clone())
        } else if let Some(ufrag) = stun::request_for(data) {
            match s.by_ufrag.get(&ufrag).cloned() {
                Some((id, tx)) => {
                    s.by_addr.insert(from, (id, tx.clone()));
                    Some(tx)
                }
                None => None,
            }
        } else {
            if stun::is_stun(data) && n >= 20 {
                let mut txid = [0u8; 12];
                txid.copy_from_slice(&data[8..20]);
                if let Some(tx) = s.asking.remove(&txid)
                    && let Some(a) = stun::parse_response(data, &txid)
                {
                    let _ = tx.send(a);
                }
            }
            None
        };
        drop(s);
        if let Some(tx) = target {
            let _ = tx.try_send((from, data.to_vec()));
        }
    }
}

enum Owner {
    TcpOnly,
    Own(AbortHandle),
    Shared { mux: Arc<Mux>, id: u64 },
}

/// A viewer's hold on a socket. Dropping it lets go.
pub struct Lease {
    /// The socket to send on, `None` when UDP isn't allowed.
    pub socket: Option<Arc<UdpSocket>>,
    /// Its port ([`TCP_ONLY_PORT`] when there is no socket).
    pub port: u16,
    /// What STUN said this socket looks like from outside.
    pub srflx: Vec<SocketAddr>,
    owner: Owner,
    tx: mpsc::Sender<Datagram>,
}

impl Lease {
    /// Tells a shared socket which user fragment is this viewer's, so ICE checks for it arrive here.
    pub fn register(&self, ufrag: &str) {
        if let Owner::Shared { mux, id } = &self.owner {
            mux.state().by_ufrag.insert(ufrag.to_owned(), (*id, self.tx.clone()));
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        match &self.owner {
            Owner::TcpOnly => {}
            Owner::Own(t) => t.abort(),
            Owner::Shared { mux, id } => {
                let mut s = mux.state();
                s.by_ufrag.retain(|_, (i, _)| i != id);
                s.by_addr.retain(|_, (i, _)| i != id);
            }
        }
    }
}

/// Where viewers get their sockets: one each, or one shared when a port is fixed.
#[derive(Default)]
pub struct Transports {
    shared: Mutex<Option<Arc<Mux>>>,
}

impl Transports {
    /// Opens a socket for a viewer, whose datagrams come to `tx`.
    pub async fn open(&self, plan: &MediaPlan, tx: mpsc::Sender<Datagram>) -> io::Result<Lease> {
        let Some(port) = plan.port else {
            return Ok(Lease { socket: None, port: TCP_ONLY_PORT, srflx: Vec::new(), owner: Owner::TcpOnly, tx });
        };
        let mut srflx = Vec::new();
        if port == 0 {
            let socket = Arc::new(UdpSocket::bind(("0.0.0.0", 0)).await?);
            let port = socket.local_addr()?.port();
            for s in &plan.stun {
                if let Some(a) = stun::reflexive(&socket, s).await {
                    srflx.push(a);
                }
            }
            let reader = socket.clone();
            let out = tx.clone();
            let task = tokio::spawn(async move {
                let mut buf = vec![0u8; 2048];
                loop {
                    match reader.recv_from(&mut buf).await {
                        Ok((n, from)) => {
                            let _ = out.try_send((from, buf[..n].to_vec()));
                        }
                        Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                    }
                }
            })
            .abort_handle();
            return Ok(Lease { socket: Some(socket), port, srflx, owner: Owner::Own(task), tx });
        }
        let existing = self.shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().filter(|m| m.port == port);
        let mux = match existing {
            Some(m) => m,
            None => {
                let m = Mux::bind(port).await?;
                *self.shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(m.clone());
                m
            }
        };
        for s in &plan.stun {
            if let Some(a) = mux.reflexive(s).await {
                srflx.push(a);
            }
        }
        let id = {
            let mut st = mux.state();
            st.next += 1;
            st.next
        };
        Ok(Lease { socket: Some(mux.socket.clone()), port, srflx, owner: Owner::Shared { mux, id }, tx })
    }
}
