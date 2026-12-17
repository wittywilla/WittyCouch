// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! One browser watching a stream: WebRTC through `str0m`, which does no I/O of its own. The video
//! (H.264, Annex B, a frame at a time) and the audio (Opus) of the PC are sent as they arrive; what
//! the browser sends back over the `input` data channel is checked (see `input`) and passed to the
//! PC; the `control` channel carries the PC's messages (rumble, the connection's state, how the
//! stream ended) to the page as JSON.

use super::net::{Datagram, Lease, MediaPlan, Transports, candidates};
use bytes::Bytes;
use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use str0m::{
    Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig,
    change::SdpOffer,
    channel::ChannelId,
    media::{MediaKind, MediaTime, Mid, Pt},
    net::{Protocol, Receive},
};
use tokio::sync::mpsc;

/// What the stream tells a viewer.
#[derive(Debug)]
pub enum Media {
    /// One whole frame, Annex B, with the PC's 90 kHz timestamp.
    Video {
        /// The frame.
        data: Bytes,
        /// A key frame.
        key: bool,
        /// The PC's timestamp.
        pts: u32,
    },
    /// One Opus packet of this many samples at 48 kHz. An empty one stands for a packet that was lost.
    Audio {
        /// The packet.
        data: Bytes,
        /// Its length in samples.
        samples: u32,
    },
    /// A JSON message for the page.
    Control(String),
}

/// What a viewer tells the stream it belongs to.
pub trait Hooks: Send + Sync + 'static {
    /// The browser sent something over the input channel.
    fn input(&self, message: &[u8]);
    /// The browser can't show a picture until it has a key frame.
    fn key_frame(&self);
    /// The browser is, or is no longer, connected.
    fn connected(&self, up: bool);
}

/// A viewer on its way.
pub struct Viewer {
    /// The answer to the browser's offer, with the addresses it may try.
    pub answer: String,
    /// Where the stream's media goes.
    pub media: mpsc::Sender<Media>,
    /// Ends the viewer.
    pub stop: tokio::sync::oneshot::Sender<()>,
    /// Finishes when the viewer has ended.
    pub done: tokio::task::JoinHandle<()>,
}

/// Something the offer or the sockets got wrong, in words for a person.
pub type Refusal = String;

fn ufrag_of(sdp: &str) -> Option<String> {
    sdp.lines().find_map(|l| l.trim().strip_prefix("a=ice-ufrag:")).map(|s| s.trim().to_owned())
}

/// Answers a browser's offer and starts serving it. `hello` is sent over the control channel once it opens.
pub async fn start(
    offer: &str,
    plan: &MediaPlan,
    transports: &Transports,
    hooks: Arc<dyn Hooks>,
    hello: Option<String>,
) -> Result<Viewer, Refusal> {
    let offer = SdpOffer::from_sdp_string(offer).map_err(|_| "that offer couldn't be read".to_owned())?;
    let (dtx, drx) = mpsc::channel::<Datagram>(512);
    let lease = transports.open(plan, dtx).await.map_err(|e| {
        if plan.port > 0 { format!("UDP port {} can't be opened: {e}", plan.port) } else { format!("a UDP port can't be opened: {e}") }
    })?;
    let mut rtc = RtcConfig::new().clear_codecs().enable_h264(true).enable_opus(true, false).build(Instant::now());
    for (addr, base) in candidates(plan, lease.port, &lease.srflx) {
        let c = match base {
            None => Candidate::host(addr, "udp"),
            Some(base) => Candidate::server_reflexive(addr, base, "udp"),
        };
        if let Ok(c) = c {
            rtc.add_local_candidate(c);
        }
    }
    let answer = rtc.sdp_api().accept_offer(offer).map_err(|_| "that offer couldn't be read".to_owned())?.to_sdp_string();
    if let Some(u) = ufrag_of(&answer) {
        lease.register(&u);
    }
    let (mtx, mrx) = mpsc::channel::<Media>(256);
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let done = tokio::spawn(run(rtc, lease, drx, mrx, stopped, hooks, hello));
    Ok(Viewer { answer, media: mtx, stop, done })
}

#[derive(Default)]
struct Tracks {
    video: Option<(Mid, Pt)>,
    audio: Option<(Mid, Pt)>,
    control: Option<ChannelId>,
    connected: bool,
    /// A picture can only start on a key frame.
    wait_key: bool,
    video_base: Option<u32>,
    video_wraps: u64,
    video_last: u32,
    audio_samples: u64,
}

async fn run(
    mut rtc: Rtc,
    lease: Lease,
    mut datagrams: mpsc::Receiver<Datagram>,
    mut media: mpsc::Receiver<Media>,
    mut stopped: tokio::sync::oneshot::Receiver<()>,
    hooks: Arc<dyn Hooks>,
    hello: Option<String>,
) {
    let mut t = Tracks { wait_key: true, ..Tracks::default() };
    // The socket answers on every address of this machine; the connection must be told which one a
    // packet came in on, and that is the one the system would use to reach the sender.
    let mut came_in: std::collections::HashMap<std::net::IpAddr, SocketAddr> = std::collections::HashMap::new();
    let mut was_up = false;
    'run: loop {
        // Everything the connection has to say or send, until it has nothing but a time to wake at.
        let wake = loop {
            match rtc.poll_output() {
                Ok(Output::Timeout(at)) => break at,
                Ok(Output::Transmit(x)) => {
                    let _ = lease.socket.send_to(&x.contents, x.destination).await;
                }
                Ok(Output::Event(e)) => match event(&mut rtc, &mut t, &*hooks, hello.as_deref(), e) {
                    Step::Go => {}
                    Step::End => break 'run,
                },
                Err(_) => break 'run,
            }
        };
        if t.connected != was_up {
            was_up = t.connected;
            hooks.connected(was_up);
        }
        let sleep = tokio::time::sleep_until(tokio::time::Instant::from_std(wake));
        tokio::select! {
            () = sleep => {
                if rtc.handle_input(Input::Timeout(Instant::now())).is_err() { break 'run; }
            }
            d = datagrams.recv() => {
                let Some((from, data)) = d else { break 'run };
                let Ok(contents) = data.as_slice().try_into() else { continue };
                let local = *came_in.entry(from.ip()).or_insert_with(|| local_for(from, lease.port));
                let r = Receive { proto: Protocol::Udp, source: from, destination: local, contents };
                if rtc.handle_input(Input::Receive(Instant::now(), r)).is_err() { break 'run; }
            }
            m = media.recv() => {
                let Some(m) = m else { break 'run };
                send_media(&mut rtc, &mut t, &*hooks, m);
            }
            _ = &mut stopped => break 'run,
        }
    }
    if was_up {
        hooks.connected(false);
    }
    rtc.disconnect();
    // One last poll puts the goodbye on the wire before the socket is let go.
    while let Ok(Output::Transmit(x)) = rtc.poll_output() {
        let _ = lease.socket.send_to(&x.contents, x.destination).await;
    }
}

/// The address of this machine that reaches `from`, with the media port.
fn local_for(from: SocketAddr, port: u16) -> SocketAddr {
    let ip = std::net::UdpSocket::bind(("0.0.0.0", 0))
        .and_then(|s| s.connect(from).map(|()| s))
        .and_then(|s| s.local_addr())
        .map_or(std::net::Ipv4Addr::LOCALHOST.into(), |a| a.ip());
    SocketAddr::new(ip, port)
}

enum Step {
    Go,
    End,
}

fn event(rtc: &mut Rtc, t: &mut Tracks, hooks: &dyn Hooks, hello: Option<&str>, e: Event) -> Step {
    match e {
        Event::Connected => {
            t.connected = true;
            t.wait_key = true;
            hooks.key_frame();
        }
        Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
            t.connected = false;
            return Step::End;
        }
        Event::MediaAdded(m) => {
            let pt = rtc.writer(m.mid).and_then(|w| w.payload_params().next().map(str0m::format::PayloadParams::pt));
            if let Some(pt) = pt {
                match m.kind {
                    MediaKind::Video => t.video = Some((m.mid, pt)),
                    MediaKind::Audio => t.audio = Some((m.mid, pt)),
                }
            }
        }
        Event::ChannelOpen(id, label) => {
            if label == "control" {
                t.control = Some(id);
                if let Some(h) = hello
                    && let Some(mut c) = rtc.channel(id)
                {
                    let _ = c.write(false, h.as_bytes());
                }
            }
        }
        Event::ChannelData(d) => {
            if d.binary {
                hooks.input(&d.data);
            }
        }
        Event::ChannelClose(id) => {
            if t.control == Some(id) {
                t.control = None;
            }
        }
        Event::KeyframeRequest(_) => hooks.key_frame(),
        _ => {}
    }
    Step::Go
}

fn send_media(rtc: &mut Rtc, t: &mut Tracks, hooks: &dyn Hooks, m: Media) {
    match m {
        Media::Control(text) => {
            if let Some(id) = t.control
                && let Some(mut c) = rtc.channel(id)
            {
                let _ = c.write(false, text.as_bytes());
            }
        }
        Media::Video { data, key, pts } => {
            let Some((mid, pt)) = t.video else { return };
            if !t.connected {
                return;
            }
            if t.wait_key {
                if !key {
                    hooks.key_frame();
                    return;
                }
                t.wait_key = false;
            }
            // The PC's clock is 32 bits and wraps; the browser's is steady.
            let base = *t.video_base.get_or_insert(pts);
            if pts < t.video_last && t.video_last - pts > u32::MAX / 2 {
                t.video_wraps += 1;
            }
            t.video_last = pts;
            let ticks = (t.video_wraps << 32) + u64::from(pts) - u64::from(base);
            if let Some(w) = rtc.writer(mid) {
                let _ = w.write(pt, Instant::now(), MediaTime::from_90khz(ticks), data.to_vec());
            }
        }
        Media::Audio { data, samples } => {
            let Some((mid, pt)) = t.audio else { return };
            let at = t.audio_samples;
            t.audio_samples += u64::from(samples.max(1));
            if !t.connected || data.is_empty() {
                return;
            }
            if let Some(w) = rtc.writer(mid) {
                let _ = w.write(pt, Instant::now(), MediaTime::from_micros(at * 1_000_000 / 48_000), data.to_vec());
            }
        }
    }
}

/// How long a stream waits for a browser to connect before it is given up on, and how long between checks.
pub const NO_VIEWER_LIMIT: Duration = Duration::from_secs(60);
