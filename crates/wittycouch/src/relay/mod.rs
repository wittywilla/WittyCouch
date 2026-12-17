// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! One stream from a game PC to a person's browser. The stream itself is `wittycouch_host`, linked
//! in as a library: it connects to the PC, decrypts what comes, and tells this about it (see
//! [`Event`]). A [`Session`] takes that and passes it to the browser over WebRTC (`rtc`), takes the
//! browser's input back (`input`), and ends when either side does. How a stream is started is a
//! parameter, so tests run the same wiring against an event source of their own.

pub mod input;
pub mod net;
pub mod rtc;
pub mod stun;

use bytes::Bytes;
use rtc::{Hooks, Media};
use serde_json::json;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Notify, mpsc, oneshot};
use wittycouch_host::{Event, Input, SendError, Stream, StreamConfig};

pub use net::{MediaPlan, Transports};

/// How long the PC has to start streaming.
pub const START_LIMIT: Duration = Duration::from_secs(30);
/// How often a key frame may be asked for.
pub const IDR_EVERY: Duration = Duration::from_millis(300);

/// A stream the PC is sending, as far as this goes.
pub trait HostStream: Send + Sync {
    /// Queues one input for the PC. Never waits.
    fn send(&self, input: Input) -> Result<(), SendError>;
    /// Ends the stream; what is queued reaches the PC first.
    fn stop(&self);
}

/// How a stream is started: its config, and what comes back.
pub type Launcher = Arc<dyn Fn(StreamConfig) -> (Arc<dyn HostStream>, mpsc::Receiver<Event>) + Send + Sync>;

struct Real(Mutex<Option<Stream>>);

impl HostStream for Real {
    fn send(&self, input: Input) -> Result<(), SendError> {
        match &*self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) {
            Some(s) => s.send(input),
            None => Err(SendError::Closed),
        }
    }

    fn stop(&self) {
        if let Some(s) = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            tokio::spawn(s.stop());
        }
    }
}

/// The launcher that connects to a real PC.
pub fn real_launcher() -> Launcher {
    Arc::new(|config| {
        let (stream, events) = Stream::start(config);
        (Arc::new(Real(Mutex::new(Some(stream)))), events)
    })
}

/// What a stream is made of.
#[derive(Clone)]
pub struct Options {
    /// What the PC is asked for.
    pub config: StreamConfig,
    /// How it is started.
    pub launch: Launcher,
    /// The UDP side of the viewers.
    pub plan: MediaPlan,
    /// Where viewers get their sockets.
    pub transports: Arc<Transports>,
    /// How long a stream waits with nobody watching, before it ends.
    pub no_viewer_limit: Duration,
    /// How long the PC has to start.
    pub start_limit: Duration,
}

/// The picture's size and rate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Info {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Frames a second.
    pub fps: u32,
}

struct Current {
    id: u64,
    media: mpsc::Sender<Media>,
    stop: Option<oneshot::Sender<()>>,
}

struct St {
    info: Info,
    info_json: Option<String>,
    viewer: Option<Current>,
    viewing: bool,
    viewer_at: Instant,
    samples: u32,
    next_viewer: u64,
}

struct Inner {
    host: Arc<dyn HostStream>,
    plan: MediaPlan,
    transports: Arc<Transports>,
    st: Mutex<St>,
    ended: AtomicBool,
    ended_note: Notify,
    last_idr: Mutex<Option<Instant>>,
    on_end: Mutex<Option<Box<dyn FnOnce(String) + Send>>>,
    frames: AtomicU64,
    packets: AtomicU64,
}

/// A running stream.
#[derive(Clone)]
pub struct Session(Arc<Inner>);

impl Inner {
    fn st(&self) -> std::sync::MutexGuard<'_, St> {
        self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn end(&self, reason: &str) {
        if self.ended.swap(true, Ordering::SeqCst) {
            return;
        }
        let viewer = self.st().viewer.take();
        if let Some(mut v) = viewer
            && let Some(s) = v.stop.take()
        {
            let _ = s.send(());
        }
        self.ended_note.notify_waiters();
        if let Some(f) = self.on_end.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            f(reason.to_owned());
        }
    }

    fn tell(&self, v: &serde_json::Value) {
        let media = self.st().viewer.as_ref().map(|c| c.media.clone());
        if let Some(m) = media {
            let _ = m.try_send(Media::Control(v.to_string()));
        }
    }

    fn request_idr(&self) {
        let mut last = self.last_idr.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if last.is_some_and(|t| t.elapsed() < IDR_EVERY) {
            return;
        }
        *last = Some(Instant::now());
        let _ = self.host.send(Input::RequestKeyFrame);
    }

    fn to_viewer(&self, m: Media) {
        let media = self.st().viewer.as_ref().map(|c| c.media.clone());
        if let Some(tx) = media
            && tx.try_send(m).is_err()
        {
            // A viewer that can't keep up loses frames, and starts again from a key frame.
            self.request_idr();
        }
    }
}

struct ViewerHooks {
    inner: Arc<Inner>,
    id: u64,
}

impl Hooks for ViewerHooks {
    fn input(&self, message: &[u8]) {
        if !self.current() {
            return;
        }
        if let Some(i) = input::parse(message) {
            if matches!(i, Input::RequestKeyFrame) {
                self.inner.request_idr();
            } else {
                let _ = self.inner.host.send(i);
            }
        }
    }

    fn key_frame(&self) {
        if self.current() {
            self.inner.request_idr();
        }
    }

    fn connected(&self, up: bool) {
        let mut st = self.inner.st();
        if st.viewer.as_ref().is_none_or(|c| c.id != self.id) {
            return;
        }
        st.viewing = up;
        if !up {
            st.viewer_at = Instant::now();
        }
    }
}

impl ViewerHooks {
    fn current(&self) -> bool {
        self.inner.st().viewer.as_ref().is_some_and(|c| c.id == self.id)
    }
}

async fn pump(inner: Arc<Inner>, mut events: mpsc::Receiver<Event>, started: oneshot::Sender<Result<(), String>>) {
    let mut started = Some(started);
    let mut opened = false;
    while let Some(e) = events.recv().await {
        match e {
            Event::Started => {
                opened = true;
                if let Some(s) = started.take() {
                    let _ = s.send(Ok(()));
                }
            }
            Event::Failed { stage, code } => {
                if let Some(s) = started.take() {
                    let _ = s.send(Err(format!("the connection to the PC failed at its {stage} step ({code})")));
                }
            }
            Event::Terminated { reason } => {
                inner.tell(&json!({ "type": "terminated", "code": reason }));
                // Time for the page to be told before it is let go.
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Event::PoorStatus(poor) => inner.tell(&json!({ "type": "status", "poor": poor })),
            Event::VideoSetup { format, width, height, fps } => {
                let v = json!({ "type": "video", "format": format, "width": width, "height": height, "fps": fps });
                {
                    let mut st = inner.st();
                    st.info = Info { width, height, fps };
                    st.info_json = Some(v.to_string());
                }
                inner.tell(&v);
            }
            Event::AudioSetup(c) => {
                if c.samples_per_frame > 0 {
                    inner.st().samples = c.samples_per_frame;
                }
            }
            Event::Video { data, key, pts90k } => {
                inner.frames.fetch_add(1, Ordering::Relaxed);
                inner.to_viewer(Media::Video { data, key, pts: pts90k });
            }
            Event::Audio(data) => {
                inner.packets.fetch_add(1, Ordering::Relaxed);
                let samples = inner.st().samples;
                inner.to_viewer(Media::Audio { data, samples });
            }
            Event::Rumble { controller, low, high } => {
                inner.tell(&json!({ "type": "rumble", "controller": controller, "low": low, "high": high }));
            }
        }
    }
    if let Some(s) = started.take() {
        let _ = s.send(Err("the stream stopped before it began".into()));
    }
    inner.end(if opened { "the stream ended" } else { "the stream never began" });
}

async fn watch_viewer(inner: Arc<Inner>, limit: Duration) {
    let tick = (limit / 12).clamp(Duration::from_millis(20), Duration::from_secs(5));
    loop {
        let wait = inner.ended_note.notified();
        tokio::select! {
            () = tokio::time::sleep(tick) => {}
            () = wait => {}
        }
        if inner.ended.load(Ordering::SeqCst) {
            return;
        }
        let gone = {
            let st = inner.st();
            !st.viewing && st.viewer_at.elapsed() > limit
        };
        if gone {
            inner.host.stop();
            inner.end("nobody was watching");
            return;
        }
    }
}

impl Session {
    /// Starts the stream and waits for the PC to begin sending. `on_end` runs once, whatever ends it.
    pub async fn start(opts: Options, on_end: impl FnOnce(String) + Send + 'static) -> Result<Session, String> {
        let (host, events) = (opts.launch)(opts.config.clone());
        let inner = Arc::new(Inner {
            host: host.clone(),
            plan: opts.plan.clone(),
            transports: opts.transports.clone(),
            st: Mutex::new(St {
                info: Info { width: opts.config.width, height: opts.config.height, fps: opts.config.fps },
                info_json: None,
                viewer: None,
                viewing: false,
                viewer_at: Instant::now(),
                samples: 240,
                next_viewer: 0,
            }),
            ended: AtomicBool::new(false),
            ended_note: Notify::new(),
            last_idr: Mutex::new(None),
            on_end: Mutex::new(Some(Box::new(on_end))),
            frames: AtomicU64::new(0),
            packets: AtomicU64::new(0),
        });
        let (tx, rx) = oneshot::channel();
        tokio::spawn(pump(inner.clone(), events, tx));
        let fail = |inner: &Arc<Inner>, why: String| {
            host.stop();
            inner.end("it didn't start");
            why
        };
        match tokio::time::timeout(opts.start_limit, rx).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(why))) => return Err(fail(&inner, why)),
            Ok(Err(_)) => return Err(fail(&inner, "the stream stopped before it began".into())),
            Err(_) => return Err(fail(&inner, "the PC didn't start streaming in time".into())),
        }
        inner.st().viewer_at = Instant::now();
        tokio::spawn(watch_viewer(inner.clone(), opts.no_viewer_limit));
        Ok(Session(inner))
    }

    /// Answers a browser's offer. A new offer replaces the viewer that was there.
    pub async fn offer(&self, sdp: &str) -> Result<String, String> {
        const ENDED: &str = "this stream has ended";
        if self.ended() {
            return Err(ENDED.into());
        }
        let (id, hello) = {
            let mut st = self.0.st();
            st.next_viewer += 1;
            (st.next_viewer, st.info_json.clone())
        };
        let hooks = Arc::new(ViewerHooks { inner: self.0.clone(), id });
        let v = rtc::start(sdp, &self.0.plan, &self.0.transports, hooks, hello).await?;
        let old = {
            let mut st = self.0.st();
            if self.0.ended.load(Ordering::SeqCst) {
                drop(st);
                let _ = v.stop.send(());
                return Err(ENDED.into());
            }
            st.viewer_at = Instant::now();
            st.viewing = false;
            st.viewer.replace(Current { id, media: v.media.clone(), stop: Some(v.stop) })
        };
        if let Some(mut o) = old
            && let Some(s) = o.stop.take()
        {
            let _ = s.send(());
        }
        self.0.request_idr();
        Ok(v.answer)
    }

    /// The picture's size and rate, as the PC said once it began.
    pub fn info(&self) -> Info {
        self.0.st().info
    }

    /// Whether a browser is connected now.
    pub fn viewing(&self) -> bool {
        self.0.st().viewing
    }

    /// Ends the stream.
    pub fn close(&self) {
        self.0.host.stop();
        self.0.end("the stream was closed");
    }

    /// Whether it has ended.
    pub fn ended(&self) -> bool {
        self.0.ended.load(Ordering::SeqCst)
    }

    /// Waits until it has ended.
    pub async fn wait_ended(&self) {
        loop {
            let n = self.0.ended_note.notified();
            if self.ended() {
                return;
            }
            n.await;
        }
    }

    /// How many video frames and audio packets have come from the PC.
    pub fn counts(&self) -> (u64, u64) {
        (self.0.frames.load(Ordering::Relaxed), self.0.packets.load(Ordering::Relaxed))
    }

    /// Passes input on as a browser's data channel would.
    pub fn input(&self, message: &[u8]) -> bool {
        match input::parse(message) {
            Some(i) => self.0.host.send(i).is_ok(),
            None => false,
        }
    }
}

/// A video frame as the PC's stream gives it, for tests that stand in for the PC.
pub fn frame(data: &[u8], key: bool, pts90k: u32) -> Event {
    Event::Video { data: Bytes::copy_from_slice(data), key, pts90k }
}
