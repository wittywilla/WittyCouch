// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Starting a game and the stream of it, and what a person does with the stream afterwards.

use crate::{
    app::{App, Streaming},
    fail::{Fail, Res},
    hosts::{connect_message, tracing_note},
    play::{Clean, PlayRequest, clean_session_url, resolve_allowed},
    relay::{MediaPlan, Options, Session},
    settings::{Settings, Who},
    starts::{Start, Waited},
};
use serde::Serialize;
use std::{net::IpAddr, sync::Arc, time::Duration};
use wittycouch_gamestream::{Client, Error, Reach, StreamOptions, classify};
use wittycouch_host::{Remote, StreamConfig};

/// The most an offer may be.
pub const MAX_OFFER: usize = 256 << 10;
/// The longest an offer may take to answer.
pub const OFFER_TIME: Duration = Duration::from_secs(45);

/// Why a stream didn't start, in words for a person.
pub fn start_error(who: &Who, err: &Error) -> Fail {
    match err {
        Error::Busy => Fail::new(409, "Another game is running on this PC, so this one can't start until it's closed."),
        Error::NotPaired => Fail::new(409, "This PC no longer trusts this account. Pair it again.").with_flag("needPair"),
        Error::CertChanged => Fail::new(
            409,
            "Something other than the PC you paired with answered, so it wasn't trusted. If you reinstalled its game-streaming host, pair it again.",
        ),
        Error::Status { message, .. } => Fail::new(502, format!("The PC couldn't start it. {message}")),
        _ => Fail::new(502, connect_message(who, err)),
    }
}

/// Why a PC that was woken for a game didn't get as far as starting it.
pub fn waited_error(who: &Who, w: Waited) -> Fail {
    match w {
        Waited::Cancelled => Fail::new(409, "Starting was cancelled.").with_flag("cancelled"),
        Waited::TimedOut => {
            Fail::new(502, "The PC didn't wake up in time. Check that Wake-on-LAN is on for it in its settings, then try again.")
                .with_flag("wakeTimedOut")
        }
        Waited::Failed(e) => start_error(who, &e),
    }
}

fn full() -> Fail {
    Fail::new(503, "This server is already streaming as many games as it's set to. Try again when one has finished.")
}

fn starting() -> Fail {
    Fail::new(409, "Your game is already starting. Give it a moment.")
}

/// A stream as its owner is told of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionView {
    /// Its id.
    pub id: String,
    /// The game's name.
    pub title: String,
    /// Picture width, once the PC has said.
    #[serde(skip_serializing_if = "is_zero")]
    pub width: u32,
    /// Picture height.
    #[serde(skip_serializing_if = "is_zero")]
    pub height: u32,
    /// Frames a second.
    #[serde(skip_serializing_if = "is_zero")]
    pub fps: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn view_of(s: &Streaming) -> SessionView {
    let i = s.session.info();
    SessionView { id: s.id.clone(), title: s.title.clone(), width: i.width, height: i.height, fps: i.fps }
}

/// Whether a PC is over the internet, which gets smaller packets and a remote stream's timing.
pub fn is_remote(ip: &str) -> bool {
    ip.parse::<IpAddr>().is_ok_and(|a| classify(a) == Reach::Public)
}

fn random<const N: usize>() -> Res<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| Fail::new(500, e.to_string()))?;
    Ok(b)
}

fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    b.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

impl App {
    /// What viewers' sockets are told to be like, from the settings.
    pub fn media_plan(&self, set: &Settings) -> MediaPlan {
        MediaPlan {
            port: set.media_port,
            public_ip: set.public_ip.parse::<IpAddr>().ok(),
            stun: set.stun_servers(),
            loopback: self.tuning.loopback_media,
        }
    }

    /// Starts a game and the stream of it, for one person.
    #[allow(clippy::too_many_arguments)]
    pub async fn start_stream(
        self: &Arc<Self>,
        who: &Who,
        set: &Settings,
        client: Client,
        app_id: i64,
        q: Clean,
        host_id: i64,
    ) -> Res<Arc<Streaming>> {
        {
            let mut st = self.st();
            let mine = st.sessions.values().filter(|s| s.user == who.id).count();
            let others = st.sessions.len() - mine + st.starting.len();
            if st.starting.contains(&who.id) {
                return Err(starting());
            }
            if others >= set.max_streams {
                return Err(full());
            }
            st.starting.insert(who.id.clone());
        }
        // Held until the person is no longer counted as starting, so a cancel can be followed by a start.
        let start = self.starts.begin(&who.id);
        let r = self.start_stream_inner(who, set, client, app_id, q, host_id, &start).await;
        self.st().starting.remove(&who.id);
        drop(start);
        r
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_stream_inner(
        self: &Arc<Self>,
        who: &Who,
        set: &Settings,
        client: Client,
        app_id: i64,
        q: Clean,
        host_id: i64,
        start: &Start,
    ) -> Res<Arc<Streaming>> {
        // A PC that is asleep is woken, and waited for, rather than turned away.
        let wake = || self.wake(who, set, &host_id.to_string()).is_ok();
        let info = start.awake(&client, self.tuning.wake_wait, wake).await.map_err(|w| waited_error(who, w))?;
        let apps = client.apps().await.map_err(|e| start_error(who, &e))?;
        let title = apps.iter().find(|a| a.id == app_id).map(|a| a.title.clone()).filter(|t| !t.is_empty());
        let Some(title) = title else {
            return Err(Fail::new(404, "That PC doesn't offer that any more."));
        };
        let ip = resolve_allowed(client.address(), self.policy(who, set)).await.map_err(|e| start_error(who, &e))?;
        let o = StreamOptions {
            app_id,
            width: q.width,
            height: q.height,
            fps: q.fps,
            key: random()?,
            iv: random()?,
            ..StreamOptions::default()
        };
        if info.current_game != 0 && info.current_game != app_id {
            return Err(start_error(who, &Error::Busy));
        }
        // One stream per person: starting another ends the last one, as with any game here. Only now
        // that this one can go ahead, as a refusal shouldn't cost anyone what they were playing.
        let mine: Vec<_> = self.st().sessions.values().filter(|s| s.user == who.id).cloned().collect();
        for s in mine {
            s.session.close();
        }
        let launched =
            if info.current_game == 0 { client.launch(&o).await } else { client.resume(&o).await }.map_err(|e| start_error(who, &e))?;
        let rtsp = clean_session_url(&launched.session_url, &ip).map_err(|e| start_error(who, &e))?;
        let sid = hex(&random::<16>()?);
        let remote = is_remote(&ip);
        let mut config = StreamConfig::new(ip.clone(), info.version.clone(), o.key, o.iv);
        config.rtsp_url = Some(rtsp);
        config.codec_modes = u32::try_from(info.codec_modes).unwrap_or(0);
        config.width = q.width;
        config.height = q.height;
        config.fps = q.fps;
        config.bitrate_kbps = q.bitrate;
        config.packet_size = if remote { 1024 } else { 1392 };
        config.remote = if remote { Remote::Remote } else { Remote::Local };
        let opts = Options {
            config,
            launch: self.launcher.clone(),
            plan: self.media_plan(set),
            transports: self.transports.clone(),
            no_viewer_limit: self.tuning.no_viewer_limit,
            start_limit: self.tuning.start_limit,
        };
        let app = self.clone();
        let (user, id) = (who.clone(), sid.clone());
        let session = Session::start(opts, move |_reason| {
            app.st().sessions.remove(&id);
            tracing_note("a stream ended", &user, "");
        })
        .await
        .map_err(|e| Fail::new(502, e))?;
        let st = Arc::new(Streaming { id: sid.clone(), user: who.id.clone(), host_id, title, client, session });
        self.st().sessions.insert(sid.clone(), st.clone());
        if st.session.ended() {
            // Before it was listed, so nothing else would take it off.
            self.st().sessions.remove(&sid);
            return Err(Fail::new(502, "the stream ended as it started"));
        }
        tracing_note("a stream started", who, "encrypted");
        Ok(st)
    }

    /// POST /hosts/{id}/apps/{app}/play
    pub async fn play(self: &Arc<Self>, who: &Who, set: &Settings, id: &str, app: &str, req: PlayRequest) -> Res<SessionView> {
        self.user(who, set)?;
        let h = self.host_for(who, id)?;
        if set.media_port.is_none() {
            return Err(Fail::udp_not_granted());
        }
        let app_id: i64 = app.parse().map_err(|_| Fail::new(400, "bad app"))?;
        let q = req.clean();
        self.attempt(who)?;
        let client = self.client(who, set, &h, true).await?;
        let st = self.start_stream(who, set, client, app_id, q, h.id).await?;
        self.forget_status(h.id);
        Ok(view_of(&st))
    }

    /// A stream of this person's. Someone else's has "ended".
    pub fn stream_for(&self, who: &Who, sid: &str) -> Res<Arc<Streaming>> {
        match self.st().sessions.get(sid) {
            Some(s) if s.user == who.id => Ok(s.clone()),
            _ => Err(Fail::new(404, "That stream has ended.")),
        }
    }

    /// GET /start: what this person's game is waiting for, if one is on its way.
    pub fn start_progress(&self, who: &Who) -> serde_json::Value {
        self.starts.phase(&who.id).map_or_else(|| serde_json::json!({}), |p| serde_json::json!({ "phase": p }))
    }

    /// DELETE /start: gives up the game that is on its way.
    pub async fn start_cancel(&self, who: &Who) -> serde_json::Value {
        serde_json::json!({ "ok": true, "cancelled": self.starts.cancel(&who.id).await })
    }

    /// GET /sessions/{sid}
    pub fn session(&self, who: &Who, sid: &str) -> Res<SessionView> {
        Ok(view_of(&*self.stream_for(who, sid)?))
    }

    /// POST /sessions/{sid}/webrtc: the browser's offer, and the answer.
    pub async fn webrtc(&self, who: &Who, sid: &str, sdp: &str) -> Res<String> {
        let s = self.stream_for(who, sid)?;
        if sdp.len() > MAX_OFFER {
            return Err(Fail::new(400, "That offer couldn't be read."));
        }
        match tokio::time::timeout(OFFER_TIME, s.session.offer(sdp)).await {
            Ok(Ok(a)) => Ok(a),
            Ok(Err(e)) => Err(Fail::new(502, e)),
            Err(_) => Err(Fail::new(502, "the offer took too long to answer")),
        }
    }

    /// DELETE /sessions/{sid}: stops streaming, and with `quit` ends the game too.
    pub async fn end(&self, who: &Who, sid: &str, quit: bool) -> Res<serde_json::Value> {
        let s = self.stream_for(who, sid)?;
        s.session.close();
        if quit {
            if let Err(e) = s.client.quit().await {
                eprintln!("wittycouch: ending the game: {e}");
            }
            self.forget_status(s.host_id);
        }
        Ok(serde_json::json!({ "ok": true }))
    }

    /// Ends every stream and pairing: the server is going away.
    pub fn stop_all(&self) {
        let (streams, pairs): (Vec<_>, Vec<_>) = {
            let st = self.st();
            (st.sessions.values().cloned().collect(), st.pairs.values().filter_map(|p| p.cancel.clone()).collect())
        };
        for c in pairs {
            c.cancel();
        }
        for s in streams {
            s.session.close();
        }
    }
}
