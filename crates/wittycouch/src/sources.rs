// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The data behind the Game PCs screens (screens.json), which every app draws, a television's
//! included: a person's PCs, the PCs found on the network, one PC and what can be done to it, and
//! what a PC offers. The commands the rows carry call the module's routes (api.json) by operation.

use crate::{
    app::App,
    hosts::{FoundView, HostView},
    settings::{Settings, Who},
    store::PcHost,
};
use futures_util::future::join_all;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};
use witty::module::{SourceAnswer, SourceRequest};
use wittycouch_gamestream::DEFAULT_PORT;

/// How long a page waits for an answer before it is shown with what is already known.
const PAGE_WAIT: Duration = Duration::from_millis(400);
/// How long what a search of the network found is good for.
const LOOK_LIFE: Duration = Duration::from_secs(60);
/// How soon a page asks again while something is still being asked.
const SOON: i64 = 2;

/// The person's PCs, each opening its page.
pub const HOSTS: &str = "wittycouch.hosts";
/// PCs answering on this server's network, each with Add.
pub const FOUND: &str = "wittycouch.found";
/// One PC: how it is, and what can be done to it.
pub const HOST: &str = "wittycouch.host";
/// What one PC offers.
pub const APPS: &str = "wittycouch.apps";

/// Where a device gets the client app that plays a PC's games.
pub const INSTALL: &str = "wittycouch.install";

/// The administrator's settings, each row saving itself.
pub const SETTINGS: &str = "wittycouch.settings";
/// Every source screens.json names, all of which the module has to answer.
pub const ALL: [&str; 6] = [HOSTS, FOUND, HOST, APPS, INSTALL, SETTINGS];
/// The page of those settings.
pub const PAGE_SETTINGS: &str = "wittycouch-settings";

/// The page of a person's PCs.
#[cfg(test)]
pub const PAGE_HOSTS: &str = "wittycouch";
/// The page of one PC.
pub const PAGE_HOST: &str = "wittycouch-host";
/// The page that plays a game.
pub const PAGE_PLAY: &str = "wittycouch-play";

/// The commands, as screens.json names them.
pub const CMD_ADD: &str = "wittycouch:host.add";
/// Wake a PC.
pub const CMD_WAKE: &str = "wittycouch:host.wake";
/// End what's running on a PC.
pub const CMD_QUIT: &str = "wittycouch:host.quit";
/// Start pairing.
pub const CMD_PAIR: &str = "wittycouch:host.pair";
/// Stop pairing.
pub const CMD_PAIR_CANCEL: &str = "wittycouch:host.pairCancel";
/// Read what a PC offers again.
pub const CMD_APPS_REFRESH: &str = "wittycouch:apps.refresh";
/// Remove a PC.
pub const CMD_REMOVE: &str = "wittycouch:host.remove";
/// Show a PC's desktop among its games, or not.
pub const CMD_DESKTOP: &str = "wittycouch:apps.desktop";

/// What a PC's page says about waking it.
#[derive(Debug, PartialEq, Eq)]
pub enum Wake {
    /// A row that sends the signal, with its title.
    Offer(&'static str),
    /// The signal was sent a short while ago: no button, a note that it is being waited for.
    Waiting,
    /// Nothing to wake.
    Nothing,
}

/// What a PC's page offers for waking, given whether it can be woken, how the PC is, and how long
/// ago the signal was sent. A signal not answered after `late` offers to send it again.
pub fn wake_step(can_wake: bool, state: &str, since: Option<Duration>, late: Duration) -> Wake {
    if !can_wake {
        return Wake::Nothing;
    }
    match since {
        Some(t) if state == "asleep" && t < late => Wake::Waiting,
        Some(_) if state == "asleep" => Wake::Offer("Try again"),
        _ => Wake::Offer("Wake it up"),
    }
}

/// The client app for a device's system, as a row that opens its own download page. These are the
/// pages `src/plan.ts` (`installFor`) names, and `tests/plan.test.mjs` holds the page to the same ones.
pub fn install_rows(os: &str) -> Vec<Row> {
    let (name, url, note) = match os {
        "android" | "androidtv" => (
            "Moonlight for Android",
            "https://play.google.com/store/apps/details?id=com.limelight",
            "Android TV and Google TV have it too: search the TV's Play Store for Moonlight.",
        ),
        "firetv" => ("Moonlight for Fire TV", "https://www.amazon.com/gp/product/B00JK4MFN2", "Free, GPL-3.0."),
        "ios" => ("Moonlight for iPhone and iPad", "https://apps.apple.com/us/app/moonlight-game-streaming/id1000551566", "Free, GPL-3.0."),
        "tvos" => (
            "Moonlight for Apple TV",
            "https://apps.apple.com/us/app/moonlight-game-streaming/id1000551566",
            "On the Apple TV, open the App Store and search for Moonlight.",
        ),
        _ => return Vec::new(),
    };
    let mut r = view(&format!("install-{os}"), &format!("Get {name}"), note, "download");
    r.insert("action".into(), json!({ "type": "external", "url": url }));
    vec![r]
}

type Row = BTreeMap<String, Value>;

fn row(pairs: Vec<(&str, Value)>) -> Row {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn view(id: &str, title: &str, subtitle: &str, icon: &str) -> Row {
    let mut r = row(vec![("id", json!(id)), ("kind", json!("view")), ("title", json!(title)), ("icon", json!(icon))]);
    if !subtitle.is_empty() {
        r.insert("subtitle".into(), json!(subtitle));
    }
    r
}

fn command(r: &mut Row, op: &str, host: &str, confirm: &str) {
    let mut a = json!({ "type": "command", "op": op, "item": host, "params": { "id": host } });
    if !confirm.is_empty() {
        a["confirm"] = json!(confirm);
    }
    r.insert("action".into(), a);
}

/// One row for each of the administrator's settings (settings.json), saved as soon as it changes.
pub fn settings_rows(set: &Settings) -> Vec<Row> {
    let save = json!({
        "type": "command",
        "op": "settings.save",
        "params": { "module": "wittycouch", "page": PAGE_SETTINGS, "scope": "server" },
    });
    let setting = |name: &str, title: &str, about: &str, icon: &str, mut control: Value| {
        control["name"] = json!(name);
        control["save"] = save.clone();
        let mut r = view(&format!("setting-{name}"), title, about, icon);
        r.insert("control".into(), control);
        r
    };
    let switch = |on: bool| json!({ "type": "switch", "value": on });
    let text = |v: &str, max: u32| json!({ "type": "field", "value": v, "maxLength": max });
    let access = json!({
        "type": "select",
        "value": set.access.word(),
        "options": [
            { "value": "adults", "label": "Adult profiles with no limits set" },
            { "value": "everyone", "label": "Everyone, Kids and Guest profiles too" },
            { "value": "admins", "label": "Admins only" },
        ],
    });
    vec![
        setting("access", "Who can use it", "A PC's desktop is outside anything age limits can reach.", "users", access),
        setting(
            "private",
            "PCs on this server's own network",
            "The server connects wherever a person says.",
            "devices",
            switch(set.private),
        ),
        setting("internet", "PCs over the internet", "Such as a friend's.", "devices", switch(set.internet)),
        setting(
            "customPorts",
            "Ports other than the usual one",
            "Off makes it harder to look for what's open on a network.",
            "plug",
            switch(set.custom_ports),
        ),
        setting(
            "maxStreams",
            "Streams at once",
            "Across the whole server.",
            "game",
            json!({ "type": "slider", "value": set.max_streams, "min": 1, "max": 16, "step": 1 }),
        ),
        setting(
            "publicIp",
            "This server's public address",
            "For browsers away from home. May be empty.",
            "plug",
            text(&set.public_ip, 100),
        ),
        setting("stun", "STUN server", "Empty: nothing leaves your network.", "plug", text(&set.stun, 300)),
    ]
}

/// The row that shows or hides the desktop, saved as soon as it is changed.
fn desktop_switch(on: bool) -> Row {
    let mut r = view("desktop", "Show the desktop too", "It gives control of the whole PC.", "devices");
    r.insert(
        "control".into(),
        json!({ "type": "switch", "name": "desktop", "value": on, "save": { "type": "command", "op": CMD_DESKTOP } }),
    );
    r
}

/// A page of rows, from where the request's cursor says.
pub fn page(req: &SourceRequest, all: Vec<Row>) -> SourceAnswer {
    let start = req.cursor.as_deref().and_then(|c| c.parse::<usize>().ok()).unwrap_or(0).min(all.len());
    let left = all.len() - start;
    let take = match req.limit {
        Some(l) if l > 0 => usize::try_from(l).map_or(left, |l| l.min(left)),
        _ => left,
    };
    let total = all.len();
    let items: Vec<Row> = all.into_iter().skip(start).take(take).collect();
    let end = start + items.len();
    SourceAnswer {
        next: (end < total).then(|| end.to_string()),
        items,
        total: Some(i64::try_from(total).unwrap_or(i64::MAX)),
        ..Default::default()
    }
}

fn escape(s: &str) -> String {
    s.bytes().fold(String::new(), |mut o, b| {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(char::from(b));
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
        o
    })
}

/// What a PC's state is called in a row's end.
pub fn state_word(v: &HostView) -> &'static str {
    if v.state == "checking" {
        return "Checking";
    }
    if !v.paired || v.state == "not-paired" {
        return "Needs pairing";
    }
    match v.state.as_str() {
        "busy" => "Playing",
        "online" => "Online",
        "asleep" => "Asleep",
        "cert-changed" => "Not trusted",
        _ => "Not available",
    }
}

fn subtitle_of(v: &HostView) -> String {
    match (&v.current_game, v.state.as_str()) {
        (Some(g), "busy") if !g.is_empty() => format!("Running: {g}"),
        _ => v.message.clone(),
    }
}

fn param(req: &SourceRequest, k: &str) -> String {
    match req.params.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

impl App {
    /// The rows of a source, for this person.
    pub async fn rows(self: &Arc<Self>, who: &Who, set: &Settings, source: &str, req: &SourceRequest) -> Vec<Row> {
        // An administrator sets who may use it, so has these whatever the answer.
        if source == SETTINGS {
            return if who.admin { settings_rows(set) } else { Vec::new() };
        }
        if !who.allowed(set) {
            return Vec::new();
        }
        match source {
            HOSTS => {
                let pcs = self.pcs_known(who, set).await;
                if pcs.is_empty() {
                    let mut add = view("add", "No PCs yet", "Add the PC you want to play from.", "devices");
                    add.insert("trailing".into(), json!("Add a PC"));
                    add.insert("route".into(), json!("/page/wittycouch-add"));
                    return vec![add];
                }
                pcs.iter()
                    .map(|v| {
                        let mut r = view(&format!("host-{}", v.id), &v.name, &subtitle_of(v), "devices");
                        r.insert("trailing".into(), json!(state_word(v)));
                        r.insert("route".into(), json!(format!("/page/{PAGE_HOST}?item={}&name={}", v.id, escape(&v.name))));
                        r
                    })
                    .collect()
            }
            FOUND => {
                let Some((list, looking)) = self.look(who, set).await else {
                    return vec![view("later", "That's a lot of connection attempts", "Try again in a few minutes.", "warning")];
                };
                if list.is_empty() && looking {
                    return vec![view("looking", "Looking on this network", "PCs that answer appear here.", "search")];
                }
                list.iter()
                    .map(|f| {
                        let addr = address_of(f);
                        let mut r = view(&format!("found-{addr}"), &f.name, &f.address, "devices");
                        if f.added {
                            r.insert("trailing".into(), json!("Added"));
                        } else {
                            r.insert("trailing".into(), json!("Add"));
                            r.insert(
                                "action".into(),
                                json!({ "type": "command", "op": CMD_ADD, "item": addr, "params": { "address": addr } }),
                            );
                        }
                        r
                    })
                    .collect()
            }
            HOST | APPS => {
                let Some(h) = param(req, "host").parse::<i64>().ok().and_then(|id| self.store.host_of(&who.id, id)) else {
                    return Vec::new();
                };
                if source == HOST { self.host_rows(who, set, &h).await } else { self.app_rows(who, set, &h, &param(req, "mode")).await }
            }
            INSTALL => install_rows(&param(req, "os")),
            _ => Vec::new(),
        }
    }

    /// How soon to ask for a source again, while the network or a PC hasn't answered yet.
    pub fn asking_again(&self, who: &Who, source: &str) -> Option<i64> {
        let st = self.st();
        let waiting = match source {
            FOUND => st.finding.contains(&who.id),
            HOSTS => self.store.hosts_of(&who.id).iter().any(|h| st.asking.contains(&h.id)),
            _ => false,
        };
        waiting.then_some(SOON)
    }

    /// A person's PCs as far as they are known: each is asked how it is, and one that takes longer than a page
    /// should wait says so and is shown when it has answered.
    pub(crate) async fn pcs_known(self: &Arc<Self>, who: &Who, set: &Settings) -> Vec<HostView> {
        let hosts = self.store.hosts_of(&who.id);
        let asked: Vec<_> = hosts
            .iter()
            .filter(|h| self.st().asking.insert(h.id))
            .map(|h| {
                let (app, who, set, h) = (self.clone(), who.clone(), set.clone(), h.clone());
                tokio::spawn(async move {
                    app.status(&who, &set, &h).await;
                    app.st().asking.remove(&h.id);
                })
            })
            .collect();
        // One that goes on past this is not stopped: it keeps what it learns for the next look.
        drop(tokio::time::timeout(PAGE_WAIT, join_all(asked)).await);
        let st = self.st();
        hosts
            .into_iter()
            .map(|h| {
                let known = st.statuses.get(&h.id).map(|(_, s)| s.clone());
                let state = known.as_ref().map_or_else(|| "checking".to_owned(), |s| s.state.clone());
                HostView {
                    id: h.id,
                    name: h.name,
                    address: h.address,
                    port: h.port,
                    paired: !h.cert.is_empty(),
                    can_wake: !h.mac.is_empty() && state == "asleep",
                    message: known.as_ref().map_or_else(|| "Asking how it is".to_owned(), |s| s.message.clone()),
                    current_game: known.and_then(|s| s.current_game),
                    state,
                    public: h.public,
                }
            })
            .collect()
    }

    /// The PCs on this network as far as they are known, and whether it is still looking; `None` when this
    /// person has asked too often. The search goes on by itself, so no page waits for it.
    async fn look(self: &Arc<Self>, who: &Who, set: &Settings) -> Option<(Vec<FoundView>, bool)> {
        let due = {
            let st = self.st();
            !st.finding.contains(&who.id) && st.looked.get(&who.id).is_none_or(|(at, _)| at.elapsed() >= LOOK_LIFE)
        };
        if due {
            if !self.try_attempt(who) {
                return None;
            }
            let (app, who, set) = (self.clone(), who.clone(), set.clone());
            let search = tokio::spawn(async move {
                if let Ok(list) = app.find(&who, &set).await {
                    app.st().looked.insert(who.id, (Instant::now(), list));
                }
            });
            drop(tokio::time::timeout(PAGE_WAIT, search).await);
        }
        let st = self.st();
        let list = st.looked.get(&who.id).map_or_else(Vec::new, |(_, l)| l.clone());
        Some((list, st.finding.contains(&who.id)))
    }

    async fn host_rows(&self, who: &Who, set: &Settings, h: &PcHost) -> Vec<Row> {
        let v = self.view_of(who, set, h).await;
        let id = h.id.to_string();
        let mut state = view("state", &v.name, &subtitle_of(&v), "devices");
        state.insert("trailing".into(), json!(state_word(&v)));
        let mut rows = vec![state];
        let woke = self.st().wakes.get(&h.id).map(Instant::elapsed);
        match wake_step(v.can_wake, &v.state, woke, self.tuning.wake_late) {
            Wake::Offer(title) => {
                let mut r = view("wake", title, "Sends a wake-up signal. A PC usually takes under a minute, if Wake-on-LAN is on.", "plug");
                command(&mut r, CMD_WAKE, &id, "");
                rows.push(r);
            }
            Wake::Waiting => rows.push(view(
                "waking",
                "Waiting for it to answer",
                "A wake-up signal was sent. Waiting for it to answer, which usually takes under a minute.",
                "history",
            )),
            Wake::Nothing => {}
        }
        if v.state == "busy" {
            let mut r = view("quit", "End what's running", v.current_game.as_deref().unwrap_or(""), "warning");
            command(&mut r, CMD_QUIT, &id, &format!("End what's running on {}?", v.name));
            rows.push(r);
        }
        let p = self.pairing_of(h.id);
        if p.state == "waiting" {
            rows.push(view(
                "pin",
                &format!("PIN {}", p.pin),
                "On that PC, open Sunshine (https://localhost:47990), go to PIN, and type it. Don't pair over a network you don't trust.",
                "info",
            ));
            let mut r = view("pair-cancel", "Stop pairing", "", "history");
            command(&mut r, CMD_PAIR_CANCEL, &id, "");
            rows.push(r);
        } else if !v.paired || v.state == "not-paired" || v.state == "cert-changed" {
            let title = if v.paired { "Pair again" } else { "Pair this PC" };
            let sub = if p.state == "failed" && !p.message.is_empty() {
                p.message.clone()
            } else {
                "Shows a PIN to type into Sunshine on that PC.".into()
            };
            let mut r = view("pair", title, &sub, "plus");
            command(&mut r, CMD_PAIR, &id, "");
            rows.push(r);
        }
        let mut r = view(
            "remove",
            &format!("Remove {}", v.name),
            "To finish, remove this device from the paired devices in Sunshine on that PC.",
            "warning",
        );
        command(&mut r, CMD_REMOVE, &id, &format!("Remove {} from your list?", v.name));
        rows.push(r);
        rows
    }

    async fn app_rows(&self, who: &Who, set: &Settings, h: &PcHost, mode: &str) -> Vec<Row> {
        if h.cert.is_empty() {
            return Vec::new();
        }
        let apps = match self.apps_of(who, set, h, false).await {
            Ok(a) => a,
            Err(f) => return vec![view("unavailable", "Its games can't be read now", &f.message, "warning")],
        };
        let running = self.status(who, set, h).await;
        let (mut games, mut desktops) = (Vec::new(), Vec::new());
        for a in &apps {
            let mut r = view(&format!("app-{}", a.id), &a.title, "", "game");
            if running.state == "busy" && running.current_app == a.id {
                r.insert("trailing".into(), json!("Running"));
            }
            // With no UDP port granted a game can't play in the page, so it only has the other ways.
            if mode == "client" || set.media_port.is_none() {
                r.insert("subtitle".into(), json!("Play it in Moonlight on this device, once Moonlight is paired with this PC too."));
            } else {
                r.insert("route".into(), json!(format!("/page/{PAGE_PLAY}?item={}&of={}&name={}", h.id, a.id, escape(&a.title))));
            }
            if a.is_desktop { desktops.push(r) } else { games.push(r) }
        }
        // The desktop gives control of the whole PC, so it waits behind a switch. One that is
        // running is listed whatever the switch says.
        if !desktops.is_empty() {
            let shown = self.store.shows_desktop(&who.id);
            games.push(desktop_switch(shown));
            games.extend(desktops.into_iter().filter(|r| shown || r.contains_key("trailing")));
        }
        let mut again = view("refresh", "Read the list again", "Asks the PC for its games and their pictures again.", "history");
        command(&mut again, CMD_APPS_REFRESH, &h.id.to_string(), "");
        games.push(again);
        games
    }
}

/// A found PC's address as it is added by: with its port only when that isn't the usual one.
fn address_of(f: &FoundView) -> String {
    if f.port != 0 && f.port != DEFAULT_PORT { format!("{}:{}", f.address, f.port) } else { f.address.clone() }
}
