// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Finding, adding, pairing, waking and removing a person's game PCs.

use crate::{
    app::{App, HOST_LIMIT, Pairing, WAKE_EVERY},
    fail::{Fail, Res},
    settings::{Settings, Who},
    store::PcHost,
};
use futures_util::{StreamExt, future::join_all, stream};
use serde::Serialize;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use wittycouch_gamestream::{CancelToken, Client, DEFAULT_PORT, Error, MAX_FOUND, Reach, check_address, clean_address, discover, new_pin};

/// A PC as its owner sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostView {
    /// Its number.
    pub id: i64,
    /// Its name.
    pub name: String,
    /// Where it is.
    pub address: String,
    /// The base port, when it isn't the usual one.
    #[serde(skip_serializing_if = "is_zero")]
    pub port: u16,
    /// It has been paired.
    pub paired: bool,
    /// online, busy, asleep, no-sunshine, not-paired, cert-changed or error.
    pub state: String,
    /// What that means.
    pub message: String,
    /// The game that is running.
    #[serde(rename = "currentGame", skip_serializing_if = "Option::is_none")]
    pub current_game: Option<String>,
    /// It can be woken from here.
    #[serde(rename = "canWake")]
    pub can_wake: bool,
    /// It is over the internet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub public: bool,
}

fn is_zero(n: &u16) -> bool {
    *n == 0
}

/// A PC that answered on the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FoundView {
    /// Its name.
    pub name: String,
    /// Its address.
    pub address: String,
    /// Its base port.
    pub port: u16,
    /// Its server's version.
    pub version: String,
    /// It is on the person's list already.
    pub added: bool,
}

/// What reading a PC's address came to.
pub struct Checked {
    /// The name or address.
    pub host: String,
    /// The base port, 0 for the usual one.
    pub port: u16,
    /// What kind of network it is on.
    pub reach: Reach,
}

/// The longest wait to answer is `answer_wait`: "refused" comes back at once, and "nobody there"
/// only after the wait, which would tell anyone but an administrator what is on the network as
/// surely as saying so.
pub async fn pad_failure(who: &Who, asked: Instant, wait: Duration) {
    if who.admin {
        return;
    }
    tokio::time::sleep_until(tokio::time::Instant::from_std(asked + wait)).await;
}

/// An administrator gets the reason, and anyone else gets one sentence.
pub fn connect_message(who: &Who, err: &Error) -> String {
    if matches!(err, Error::Blocked(_)) {
        return "That address isn't allowed here.".into();
    }
    if !who.admin {
        return "That PC didn't answer as a game-streaming host. Check the address, that it's on, and that the host is running.".into();
    }
    match err {
        Error::Refused => "That PC is on, but its game-streaming host isn't running.".into(),
        Error::BadAnswer => "Something answered at that address, but it isn't a game-streaming host.".into(),
        _ => "That PC didn't answer. Check the address, that it's on, and that its game-streaming host is running.".into(),
    }
}

fn reach_name(r: Reach) -> &'static str {
    match r {
        Reach::Public => "internet",
        Reach::Private => "private",
        Reach::Loopback => "this machine",
        _ => "unknown",
    }
}

fn pair_message(e: &Error) -> String {
    match e {
        Error::Cancelled => "Pairing was cancelled.".into(),
        Error::WrongPin | Error::PairTimedOut | Error::AlreadyPairing | Error::Imposter | Error::TooOld => format!("{e}."),
        _ => format!("Pairing didn't finish: {e}."),
    }
}

impl App {
    /// How a PC is, with its name, for its owner.
    pub async fn view_of(&self, who: &Who, set: &Settings, h: &PcHost) -> HostView {
        let st = self.status(who, set, h).await;
        // The hardware address may just have been learned.
        let mac = self.store.host_of(&h.user, h.id).map_or_else(|| h.mac.clone(), |x| x.mac);
        HostView {
            id: h.id,
            name: h.name.clone(),
            address: h.address.clone(),
            port: h.port,
            paired: !h.cert.is_empty(),
            can_wake: !mac.is_empty() && st.state == "asleep",
            state: st.state,
            message: st.message,
            current_game: st.current_game,
            public: h.public,
        }
    }

    /// Every one of a person's PCs, asked at once.
    pub async fn views_of(&self, who: &Who, set: &Settings, hosts: &[PcHost]) -> Vec<HostView> {
        join_all(hosts.iter().map(|h| self.view_of(who, set, h))).await
    }

    /// GET /hosts
    pub async fn hosts(&self, who: &Who, set: &Settings) -> Res<Vec<HostView>> {
        self.user(who, set)?;
        let hosts = self.store.hosts_of(&who.id);
        Ok(self.views_of(who, set, &hosts).await)
    }

    /// Applies this person's rules to an address they typed.
    pub async fn check(&self, who: &Who, set: &Settings, address: &str) -> Res<Checked> {
        let (host, port) = clean_address(address).map_err(|e| Fail::new(400, e.to_string()))?;
        let asked = Instant::now();
        let reach = match check_address(&host).await {
            Ok(r) => r,
            Err(e) => {
                // Whether a name resolves here is a question about this network.
                if !who.admin {
                    pad_failure(who, asked, self.tuning.answer_wait).await;
                    return Err(Fail::new(400, connect_message(who, &e)));
                }
                return Err(Fail::new(400, e.to_string()));
            }
        };
        if port != 0 && port != DEFAULT_PORT && !who.admin && !set.custom_ports {
            return Err(Fail::new(
                400,
                "This server only connects to a game-streaming host's usual port. Ask whoever runs it to allow others.",
            ));
        }
        let policy = self.policy(who, set);
        match reach {
            Reach::Loopback if policy.deny_loopback => {
                Err(Fail::new(400, "That address is this server itself, which this can't connect to."))
            }
            Reach::Private if policy.deny_private => {
                Err(Fail::new(400, "This server has been set not to connect to PCs on its own network."))
            }
            Reach::Public if !policy.allow_public => {
                Err(Fail::new(400, "This server has been set not to connect to PCs over the internet."))
            }
            _ => Ok(Checked { host, port, reach }),
        }
    }

    /// Who on this server's network runs a game-stream server, as this person may reach it.
    pub async fn find(&self, who: &Who, set: &Settings) -> Res<Vec<FoundView>> {
        let policy = self.policy(who, set);
        if policy.deny_private {
            return Ok(Vec::new());
        }
        if !self.st().finding.insert(who.id.clone()) {
            return Err(Fail::new(409, "Already looking. Try again in a moment."));
        }
        let found = match &self.tuning.found {
            Some(f) => f.clone(),
            None => discover(Duration::from_secs(3), MAX_FOUND).await,
        };
        let mine = self.store.hosts_of(&who.id);
        let out: Vec<Option<FoundView>> = stream::iter(found)
            .map(|f| {
                let mine = &mine;
                async move {
                    let c = Client::new(f.address.clone()).with_port(f.port).with_policy(policy);
                    let info = c.hello().await.ok()?;
                    let added = mine.iter().any(|h| h.uuid.eq_ignore_ascii_case(&info.uuid));
                    Some(FoundView { name: info.name, address: f.address, port: f.port, version: info.version, added })
                }
            })
            .buffer_unordered(8)
            .collect()
            .await;
        self.st().finding.remove(&who.id);
        Ok(out.into_iter().flatten().collect())
    }

    /// GET /find
    pub async fn find_route(&self, who: &Who, set: &Settings) -> Res<Vec<FoundView>> {
        self.user(who, set)?;
        if self.policy(who, set).deny_private {
            return Ok(Vec::new());
        }
        if self.st().finding.contains(&who.id) {
            return Err(Fail::new(409, "Already looking. Try again in a moment."));
        }
        self.attempt(who)?;
        self.find(who, set).await
    }

    /// POST /hosts: adds a PC to this person's list. It has to answer as a game-stream server.
    pub async fn add(&self, who: &Who, set: &Settings, address: &str, name: &str) -> Res<HostView> {
        self.user(who, set)?;
        // The address is checked before an attempt is counted.
        let c = self.check(who, set, address).await?;
        if self.store.count(&who.id) >= HOST_LIMIT {
            return Err(Fail::new(409, "That's as many PCs as one account can have. Remove one first."));
        }
        self.attempt(who)?;
        let client = Client::new(c.host.clone()).with_port(c.port).with_policy(self.policy(who, set));
        let asked = Instant::now();
        let info = match client.hello().await {
            Ok(i) => i,
            Err(e) => {
                pad_failure(who, asked, self.tuning.answer_wait).await;
                return Err(Fail::new(502, connect_message(who, &e)));
            }
        };
        let mut name = name.trim().to_owned();
        if name.is_empty() {
            name = info.name.clone();
        }
        if name.is_empty() {
            name = "Game PC".into();
        }
        let name: String = name.chars().take(100).collect();
        let h = self
            .store
            .upsert(&who.id, &name, &c.host, c.port, &info.uuid, c.reach == Reach::Public)
            .map_err(|e| Fail::new(500, e.to_string()))?;
        tracing_note("a PC was added", who, reach_name(c.reach));
        // What the last search found says so at once.
        if let Some((_, list)) = self.st().looked.get_mut(&who.id) {
            list.iter_mut().filter(|f| f.address == c.host).for_each(|f| f.added = true);
        }
        Ok(self.view_of(who, set, &h).await)
    }

    /// PATCH /hosts/{id}
    pub async fn rename(&self, who: &Who, set: &Settings, id: &str, name: &str) -> Res<HostView> {
        self.user(who, set)?;
        let mut h = self.host_for(who, id)?;
        let name = name.trim();
        if name.is_empty() || name.len() > 100 {
            return Err(Fail::new(400, "A name is required, up to 100 characters."));
        }
        self.store.rename(h.id, name).map_err(|e| Fail::new(500, e.to_string()))?;
        h.name = name.into();
        Ok(self.view_of(who, set, &h).await)
    }

    /// Forgets a PC. That PC keeps this account on its own list.
    pub fn forget_host(&self, h: &PcHost) -> std::io::Result<()> {
        {
            let mut st = self.st();
            if let Some(c) = st.pairs.remove(&h.id).and_then(|p| p.cancel) {
                c.cancel();
            }
            st.statuses.remove(&h.id);
            st.apps.remove(&h.id);
            st.wakes.remove(&h.id);
        }
        // What was streaming from it stops.
        let sessions: Vec<_> = self.st().sessions.values().filter(|s| s.host_id == h.id && s.user == h.user).cloned().collect();
        for s in sessions {
            s.session.close();
        }
        self.store.remove(h.id)?;
        self.remove_art(&h.user, h.id);
        self.remove_list(&h.user, h.id);
        Ok(())
    }

    /// DELETE /hosts/{id}
    pub async fn remove(&self, who: &Who, set: &Settings, id: &str) -> Res<serde_json::Value> {
        self.user(who, set)?;
        let h = self.host_for(who, id)?;
        self.forget_host(&h).map_err(|e| Fail::new(500, e.to_string()))?;
        Ok(serde_json::json!({ "ok": true, "note": "To finish, remove this device from the paired devices in Sunshine on that PC." }))
    }

    /// Keeps whether a person sees a PC's desktop among its games.
    pub fn show_desktop(&self, who: &Who, set: &Settings, on: bool) -> Res<()> {
        self.user(who, set)?;
        self.store.set_shows_desktop(&who.id, on).map_err(|e| Fail::new(500, e.to_string()))
    }

    /// How pairing a PC is going; state `none` when nothing has been started.
    pub fn pairing_of(&self, host: i64) -> Pairing {
        self.st().pairs.get(&host).cloned().unwrap_or(Pairing {
            pin: String::new(),
            state: "none".into(),
            message: String::new(),
            kind: String::new(),
            cancel: None,
        })
    }

    /// POST /hosts/{id}/pair: starts pairing, or answers with the pairing already waiting.
    pub async fn start_pair(self: &Arc<Self>, who: &Who, set: &Settings, id: &str) -> Res<Pairing> {
        self.user(who, set)?;
        let h = self.host_for(who, id)?;
        if let Some(p) = self.st().pairs.get(&h.id).filter(|p| p.state == "waiting") {
            return Ok(p.clone());
        }
        self.attempt(who)?;
        let pin = new_pin();
        let cancel = CancelToken::new();
        let p = Pairing {
            pin: pin.clone(),
            state: "waiting".into(),
            message: String::new(),
            kind: "couch".into(),
            cancel: Some(cancel.clone()),
        };
        {
            let mut st = self.st();
            // While that attempt was counted, another may have begun.
            if let Some(other) = st.pairs.get(&h.id).filter(|p| p.state == "waiting") {
                return Ok(other.clone());
            }
            st.pairs.insert(h.id, p.clone());
        }
        let client = match self.client(who, set, &h, false).await {
            Ok(c) => c,
            Err(f) => {
                self.finish_pair(h.id, "failed", &f.message);
                return Ok(self.pairing_of(h.id));
            }
        };
        let app = self.clone();
        let user = who.id.clone();
        tokio::spawn(async move {
            match client.pair(&pin, &cancel).await {
                Ok(cert) => {
                    let pem = String::from_utf8_lossy(&cert).into_owned();
                    match app.store.set_cert(h.id, &pem) {
                        Ok(()) => {
                            app.forget_status(h.id);
                            app.finish_pair(h.id, "paired", "Paired.");
                            tracing_note("a PC was paired", &Who { id: h.user.clone(), ..Who::default() }, &user);
                        }
                        Err(e) => app.finish_pair(h.id, "failed", &e.to_string()),
                    }
                }
                Err(e) => app.finish_pair(h.id, "failed", &pair_message(&e)),
            }
        });
        Ok(p)
    }

    fn finish_pair(&self, host: i64, state: &str, message: &str) {
        if let Some(p) = self.st().pairs.get_mut(&host) {
            p.state = state.into();
            p.message = message.into();
            p.pin.clear();
            p.cancel = None;
        }
    }

    /// GET /hosts/{id}/pair
    pub fn pair_status(&self, who: &Who, set: &Settings, id: &str) -> Res<Pairing> {
        self.user(who, set)?;
        let h = self.host_for(who, id)?;
        Ok(self.pairing_of(h.id))
    }

    /// DELETE /hosts/{id}/pair
    pub fn pair_cancel(&self, who: &Who, set: &Settings, id: &str) -> Res<serde_json::Value> {
        self.user(who, set)?;
        let h = self.host_for(who, id)?;
        if let Some(c) = self.st().pairs.get(&h.id).and_then(|p| p.cancel.clone()) {
            c.cancel();
        }
        Ok(serde_json::json!({ "ok": true }))
    }

    /// POST /hosts/{id}/wake: sends the wake-up signal to one of this person's PCs.
    pub fn wake(&self, who: &Who, set: &Settings, id: &str) -> Res<serde_json::Value> {
        self.user(who, set)?;
        let h = self.host_for(who, id)?;
        if h.mac.is_empty() {
            return Err(Fail::new(409, "This PC hasn't told this account how to wake it yet. It says so when it's paired and on."));
        }
        if h.public {
            return Err(Fail::new(409, "A PC over the internet can't be woken from here."));
        }
        {
            let mut st = self.st();
            if st.wakes.get(&h.id).is_some_and(|t| t.elapsed() < WAKE_EVERY) {
                return Ok(serde_json::json!({ "ok": true }));
            }
            st.wakes.insert(h.id, Instant::now());
            st.statuses.remove(&h.id);
        }
        wittycouch_gamestream::wake(&h.mac, &h.address).map_err(|_| Fail::new(500, "The wake-up signal couldn't be sent."))?;
        Ok(serde_json::json!({
            "ok": true,
            "note": "A wake-up signal was sent. A PC usually takes under a minute, if Wake-on-LAN is on in its settings.",
        }))
    }

    /// POST /hosts/{id}/quit: ends what is running on this person's PC.
    pub async fn quit(&self, who: &Who, set: &Settings, id: &str) -> Res<serde_json::Value> {
        self.user(who, set)?;
        let h = self.host_for(who, id)?;
        let client = self.client(who, set, &h, true).await?;
        client.quit().await.map_err(|e| crate::streams::start_error(who, &e))?;
        self.forget_status(h.id);
        Ok(serde_json::json!({ "ok": true }))
    }

    /// Everything a person's PCs and keys were, forgotten: the account went.
    pub fn forget_user(&self, user: &str) {
        let streams: Vec<_> = self.st().sessions.values().filter(|s| s.user == user).cloned().collect();
        for s in streams {
            s.session.close();
        }
        self.idents_forget(user);
        self.st().attempts.remove(user);
        for h in self.store.hosts_of(user) {
            let mut st = self.st();
            if let Some(c) = st.pairs.remove(&h.id).and_then(|p| p.cancel) {
                c.cancel();
            }
            st.statuses.remove(&h.id);
            st.apps.remove(&h.id);
            st.wakes.remove(&h.id);
        }
        let _ = self.store.forget_user(user);
        let _ = std::fs::remove_dir_all(self.dir.join("identities").join(crate::app::folder_of(user)));
        self.remove_user_art(user);
        self.remove_user_lists(user);
        tracing_note("an account's PCs went with it", &Who { id: user.to_owned(), ..Who::default() }, "");
    }
}

/// A line in the log.
pub fn tracing_note(what: &str, who: &Who, extra: &str) {
    eprintln!("wittycouch: {what} (account {}{}{extra})", who.id, if extra.is_empty() { "" } else { ", " });
}
