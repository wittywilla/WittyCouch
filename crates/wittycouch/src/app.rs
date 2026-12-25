// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the routes work on: each person's PCs and keys (in the module's data folder), and what is
//! in memory: attempts, states, pairings, the lists of games and the streams.
//!
//! This makes the server connect where a person says, which needs care:
//!
//! - The connections only speak this one protocol, on its own ports, to fixed paths. Answers are
//!   parsed into a few fields, and nothing a far end says is passed back raw, so this can't be used
//!   to read other services or as a general network probe.
//! - What was refused and what timed out read the same to anyone but an administrator, as the
//!   difference is what a port scanner wants.
//! - Attempts are limited per person, and nobody but an administrator reaches this machine itself.
//! - Each person's certificate and pairings are their own, kept apart, and never shown.
//! - Who may use it, and which networks it may reach, are an administrator's settings.

use crate::{
    fail::{Fail, Res},
    hosts::FoundView,
    relay::{Launcher, Session, Transports},
    settings::{Settings, Who},
    starts::{Starts, Wait},
    store::{PcHost, Store},
};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use wittycouch_gamestream::{CancelToken, Client, Error, Found, Identity, Info, Policy, parse_mac};

/// How many attempts a person gets in a window.
pub const ATTEMPTS_LIMIT: usize = 20;
/// The window of attempts.
pub const ATTEMPTS_WINDOW: Duration = Duration::from_secs(10 * 60);
/// A game's picture from a PC, which has no use for more.
pub const MAX_APP_ART: usize = 2 << 20;
/// PCs one person may have.
pub const HOST_LIMIT: usize = 32;
/// How long a PC's state is kept before it is asked again.
pub const STATUS_LIFE: Duration = Duration::from_secs(5);
/// How long a PC's list of games is kept.
pub const APPS_LIFE: Duration = Duration::from_secs(10 * 60);
/// The least time between wake-up signals to one PC.
pub const WAKE_EVERY: Duration = Duration::from_secs(10);
/// Games listed from one PC.
pub const MAX_APPS: usize = 500;

/// What tests change; a real server leaves it as it is.
#[derive(Clone)]
pub struct Tuning {
    /// This machine may be connected to, which only a test's stand-in PC needs.
    pub allow_loopback: bool,
    /// The longest a PC is given to answer, which failures are padded to for anyone but an administrator.
    pub answer_wait: Duration,
    /// What a search of the network finds, instead of looking.
    pub found: Option<Vec<Found>>,
    /// How long a stream waits with nobody watching.
    pub no_viewer_limit: Duration,
    /// How long the PC has to start streaming.
    pub start_limit: Duration,
    /// Browsers on this machine may connect (a test's does).
    pub loopback_media: bool,
    /// How long a PC sent a wake-up signal is waited for before its page offers to send it again.
    pub wake_late: Duration,
    /// How often a PC that was woken to play is asked, and how long it is waited for.
    pub wake_wait: Wait,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            allow_loopback: false,
            answer_wait: Duration::from_secs(5),
            found: None,
            no_viewer_limit: crate::relay::rtc::NO_VIEWER_LIMIT,
            start_limit: crate::relay::START_LIMIT,
            loopback_media: false,
            wake_late: Duration::from_secs(120),
            wake_wait: Wait::default(),
        }
    }
}

/// How a PC is doing, in words for people.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PcState {
    /// online, busy, asleep, no-sunshine, not-paired, cert-changed or error.
    pub state: String,
    /// What it means.
    pub message: String,
    /// The game that is running, by name.
    #[serde(rename = "currentGame", skip_serializing_if = "Option::is_none")]
    pub current_game: Option<String>,
    /// The game that is running, by number.
    #[serde(skip)]
    pub current_app: i64,
}

impl PcState {
    fn new(state: &str, message: &str) -> Self {
        Self { state: state.into(), message: message.into(), current_game: None, current_app: 0 }
    }
}

/// How pairing a PC is going.
#[derive(Clone, Serialize)]
pub struct Pairing {
    /// The PIN to type on the PC, while waiting.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pin: String,
    /// none, waiting, paired or failed.
    pub state: String,
    /// What went wrong, or that it went right.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message: String,
    /// Always `couch`, or empty when nothing was started.
    pub kind: String,
    #[serde(skip)]
    pub(crate) cancel: Option<CancelToken>,
}

/// A game or app a PC offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PcApp {
    /// Its number on the PC.
    pub id: i64,
    /// Its name.
    pub title: String,
    /// A picture of it is kept.
    #[serde(rename = "hasArt")]
    pub has_art: bool,
    /// It hands over the whole computer rather than a game.
    #[serde(rename = "isDesktop", skip_serializing_if = "std::ops::Not::not")]
    pub is_desktop: bool,
}

/// The name a person's files go by: a digest of their id, which may be any text and so can't be part of
/// a path as it is.
pub fn folder_of(user: &str) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    Sha256::digest(user).iter().take(16).fold(String::from("u"), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// One running stream, and whose it is.
pub struct Streaming {
    /// Its id.
    pub id: String,
    /// Whose it is.
    pub user: String,
    /// Which of their PCs.
    pub host_id: i64,
    /// Its name.
    pub title: String,
    /// How to reach the PC, to end the game.
    pub client: Client,
    /// The stream itself.
    pub session: Session,
}

#[derive(Default)]
pub(crate) struct State {
    pub attempts: HashMap<String, Vec<Instant>>,
    pub statuses: HashMap<i64, (Instant, PcState)>,
    pub pairs: HashMap<i64, Pairing>,
    pub apps: HashMap<i64, (Instant, Vec<PcApp>)>,
    pub wakes: HashMap<i64, Instant>,
    pub finding: HashSet<String>,
    /// What each person's last search of the network found.
    pub looked: HashMap<String, (Instant, Vec<FoundView>)>,
    /// PCs being asked how they are.
    pub asking: HashSet<i64>,
    pub starting: HashSet<String>,
    pub sessions: HashMap<String, Arc<Streaming>>,
}

/// The module's state.
pub struct App {
    /// The module's data folder.
    pub dir: PathBuf,
    /// Everyone's PCs.
    pub store: Store,
    /// What tests change.
    pub tuning: Tuning,
    /// How a stream is started.
    pub launcher: Launcher,
    /// What each person's start is waiting for.
    pub starts: Arc<Starts>,
    pub(crate) transports: Arc<Transports>,
    idents: Mutex<HashMap<String, Arc<Identity>>>,
    id_lock: tokio::sync::Mutex<()>,
    pub(crate) state: Mutex<State>,
}

impl App {
    /// A module over a folder and a list of PCs.
    pub fn new(dir: PathBuf, store: Store, launcher: Launcher, tuning: Tuning) -> Arc<App> {
        Arc::new(App {
            dir,
            store,
            tuning,
            launcher,
            starts: Arc::new(Starts::default()),
            transports: Arc::new(Transports::default()),
            idents: Mutex::new(HashMap::new()),
            id_lock: tokio::sync::Mutex::new(()),
            state: Mutex::new(State::default()),
        })
    }

    pub(crate) fn st(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Something is going on that nobody is waiting for: a stream, one on its way, or a pairing.
    pub fn busy(&self) -> bool {
        let st = self.st();
        !st.sessions.is_empty() || !st.starting.is_empty() || st.pairs.values().any(|p| p.state == "waiting")
    }

    /// Who is let in, or the refusal that says they aren't.
    pub fn user(&self, who: &Who, set: &Settings) -> Res<()> {
        if who.allowed(set) {
            Ok(())
        } else {
            Err(Fail::new(403, "Connecting to game PCs isn't turned on for this account. Ask whoever runs this server."))
        }
    }

    /// Where this person's connections may go.
    pub fn policy(&self, who: &Who, set: &Settings) -> Policy {
        if who.admin {
            return Policy { allow_public: true, ..Policy::default() };
        }
        Policy { allow_public: set.internet, deny_private: !set.private, deny_loopback: !self.tuning.allow_loopback }
    }

    /// Counts a new connection attempt against this person's limit.
    pub fn attempt(&self, who: &Who) -> Res<()> {
        if self.try_attempt(who) {
            return Ok(());
        }
        let mut f = Fail::new(429, "That's a lot of connection attempts. Try again in a few minutes.");
        f.retry_after = Some(600);
        Err(f)
    }

    /// Counts an attempt, and says whether it is within the limit.
    pub fn try_attempt(&self, who: &Who) -> bool {
        if who.admin {
            return true;
        }
        let mut st = self.st();
        let list = st.attempts.entry(who.id.clone()).or_default();
        list.retain(|t| t.elapsed() < ATTEMPTS_WINDOW);
        if list.len() >= ATTEMPTS_LIMIT {
            return false;
        }
        list.push(Instant::now());
        true
    }

    /// This person's own key and certificate, which their PCs pair with. Making one is an RSA key,
    /// which takes seconds on a small ARM NAS: it is made on its own thread, one at a time.
    pub async fn identity(&self, user: &str) -> Res<Arc<Identity>> {
        let known = || self.idents.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(user).cloned();
        if let Some(i) = known() {
            return Ok(i);
        }
        let _one_at_a_time = self.id_lock.lock().await;
        if let Some(i) = known() {
            return Ok(i);
        }
        let dir = self.dir.join("identities").join(folder_of(user));
        let made = tokio::task::spawn_blocking(move || Identity::load_or_create(dir)).await;
        let id = match made {
            Ok(Ok(i)) => Arc::new(i),
            Ok(Err(e)) => return Err(Fail::new(500, format!("this account's game PC certificate can't be read or made: {e}"))),
            Err(e) => return Err(Fail::new(500, format!("this account's game PC certificate can't be read or made: {e}"))),
        };
        self.idents.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(user.to_owned(), id.clone());
        Ok(id)
    }

    /// A client for one of this person's PCs, pinned to its certificate once it is paired.
    pub async fn client(&self, who: &Who, set: &Settings, h: &PcHost, pinned: bool) -> Res<Client> {
        let id = self.identity(&who.id).await?;
        let mut c = Client::new(h.address.clone()).with_port(h.port).with_identity(id).with_policy(self.policy(who, set));
        if pinned && !h.cert.is_empty() {
            c = c.with_pinned_cert(h.cert.clone().into_bytes());
        }
        Ok(c)
    }

    /// One of this person's PCs. Someone else's is "not found", as if it isn't there.
    pub fn host_for(&self, who: &Who, id: &str) -> Res<PcHost> {
        let id: i64 = id.parse().ok().filter(|n| *n > 0).ok_or_else(|| Fail::new(400, "bad id"))?;
        self.store.host_of(&who.id, id).ok_or_else(|| Fail::new(404, "not found"))
    }

    pub(crate) fn forget_status(&self, id: i64) {
        self.st().statuses.remove(&id);
    }

    /// How a PC is, as a person is told.
    pub async fn status(&self, who: &Who, set: &Settings, h: &PcHost) -> PcState {
        if let Some((at, v)) = self.st().statuses.get(&h.id)
            && at.elapsed() < STATUS_LIFE
        {
            return v.clone();
        }
        let mut view = match self.client(who, set, h, true).await {
            Err(_) => PcState::new("error", "This account's certificate couldn't be read."),
            Ok(client) if h.cert.is_empty() => state_for(false, client.hello().await),
            Ok(client) => {
                let r = client.status().await;
                if let Ok(info) = &r
                    && info.mac != h.mac
                    && parse_mac(&info.mac).is_ok()
                {
                    let _ = self.store.set_mac(h.id, &info.mac);
                }
                state_for(true, r)
            }
        };
        if !who.admin && matches!(view.state.as_str(), "asleep" | "no-sunshine") {
            // Whether something refused or never answered is how ports get scanned.
            view =
                PcState::new("asleep", "This PC isn't answering. It may be asleep or off, or its game-streaming host may not be running.");
        }
        let mut st = self.st();
        if view.current_app > 0
            && let Some((_, apps)) = st.apps.get(&h.id)
            && let Some(a) = apps.iter().find(|a| a.id == view.current_app)
        {
            view.current_game = Some(a.title.clone());
        }
        st.statuses.insert(h.id, (Instant::now(), view.clone()));
        view
    }
}

/// How a PC is, from what it answered.
pub fn state_for(paired: bool, r: Result<Info, Error>) -> PcState {
    match r {
        Ok(_) if !paired => PcState::new("not-paired", "This PC is on, and needs pairing."),
        Ok(info) if info.current_game > 0 => {
            let mut s = PcState::new("busy", "A game is running on this PC.");
            s.current_app = info.current_game;
            s
        }
        Ok(_) => PcState::new("online", "Ready to play."),
        Err(Error::Refused) => {
            PcState::new("no-sunshine", "This PC is on, but its game-streaming host isn't running. Start it on that PC.")
        }
        Err(Error::NoAnswer) => PcState::new("asleep", "This PC isn't answering. It's asleep, turned off, or not on this network."),
        Err(Error::NotPaired) => PcState::new("not-paired", "This PC no longer trusts this server, so it has to be paired again."),
        Err(Error::CertChanged) => PcState::new(
            "cert-changed",
            "Something other than the PC you paired with answered at that address, so it wasn't trusted. If you reinstalled its game-streaming host, pair it again. If not, check what's at that address.",
        ),
        Err(Error::Blocked(why)) => PcState::new("error", &format!("This PC's address isn't allowed: {}", Error::Blocked(why))),
        Err(_) => PcState::new("error", "This PC answered with something that isn't from a game-streaming host."),
    }
}

impl App {
    pub(crate) fn idents_forget(&self, user: &str) {
        self.idents.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(user);
    }
}
