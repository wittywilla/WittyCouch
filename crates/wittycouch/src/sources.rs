// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The data behind the Game PCs screens (screens.json), which every app draws, a television's
//! included: a person's PCs, the PCs found on the network, one PC and what can be done to it, and
//! what a PC offers. The commands the rows carry call the module's routes (api.json) by operation.

use crate::{
    app::App,
    hosts::HostView,
    settings::{Settings, Who},
    store::PcHost,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use witty::module::{SourceAnswer, SourceRequest};
use wittycouch_gamestream::DEFAULT_PORT;

/// The person's PCs, each opening its page.
pub const HOSTS: &str = "wittycouch.hosts";
/// PCs answering on this server's network, each with Add.
pub const FOUND: &str = "wittycouch.found";
/// One PC: how it is, and what can be done to it.
pub const HOST: &str = "wittycouch.host";
/// What one PC offers.
pub const APPS: &str = "wittycouch.apps";

/// The page of a person's PCs.
#[cfg(test)]
pub const PAGE_HOSTS: &str = "wittycouch";
/// The page of one PC.
pub const PAGE_HOST: &str = "wittycouch-host";
/// The page that plays a game.
pub const PAGE_PLAY: &str = "wittycouch-play";

/// The commands, as screens.json names them.
pub const CMD_ADD: &str = "wittycouch.host.add";
/// Wake a PC.
pub const CMD_WAKE: &str = "wittycouch.host.wake";
/// End what's running on a PC.
pub const CMD_QUIT: &str = "wittycouch.host.quit";
/// Start pairing.
pub const CMD_PAIR: &str = "wittycouch.host.pair";
/// Stop pairing.
pub const CMD_PAIR_CANCEL: &str = "wittycouch.host.pairCancel";
/// Remove a PC.
pub const CMD_REMOVE: &str = "wittycouch.host.remove";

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
    SourceAnswer { next: (end < total).then(|| end.to_string()), items, total: Some(i64::try_from(total).unwrap_or(i64::MAX)) }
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
    pub async fn rows(&self, who: &Who, set: &Settings, source: &str, req: &SourceRequest) -> Vec<Row> {
        if who.id <= 0 || !who.allowed(set) {
            return Vec::new();
        }
        match source {
            HOSTS => {
                let hosts = self.store.hosts_of(who.id);
                self.views_of(who, set, &hosts)
                    .await
                    .iter()
                    .map(|v| {
                        let mut r = view(&format!("host-{}", v.id), &v.name, &subtitle_of(v), "devices");
                        r.insert("trailing".into(), json!(state_word(v)));
                        r.insert("route".into(), json!(format!("/page/{PAGE_HOST}?item={}&name={}", v.id, escape(&v.name))));
                        r
                    })
                    .collect()
            }
            FOUND => {
                if !self.try_attempt(who) {
                    return vec![view("later", "That's a lot of connection attempts", "Try again in a few minutes.", "warning")];
                }
                // Already looking, or nothing to look on: nothing.
                let Ok(list) = self.find(who, set).await else { return Vec::new() };
                list.iter()
                    .map(|f| {
                        let addr =
                            if f.port != 0 && f.port != DEFAULT_PORT { format!("{}:{}", f.address, f.port) } else { f.address.clone() };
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
                let Some(h) = param(req, "host").parse::<i64>().ok().and_then(|id| self.store.host_of(who.id, id)) else {
                    return Vec::new();
                };
                if source == HOST { self.host_rows(who, set, &h).await } else { self.app_rows(who, set, &h, &param(req, "mode")).await }
            }
            _ => Vec::new(),
        }
    }

    async fn host_rows(&self, who: &Who, set: &Settings, h: &PcHost) -> Vec<Row> {
        let v = self.view_of(who, set, h).await;
        let id = h.id.to_string();
        let mut state = view("state", &v.name, &subtitle_of(&v), "devices");
        state.insert("trailing".into(), json!(state_word(&v)));
        let mut rows = vec![state];
        if v.can_wake {
            let mut r =
                view("wake", "Wake it up", "Sends a wake-up signal. A PC usually takes under a minute, if Wake-on-LAN is on.", "plug");
            command(&mut r, CMD_WAKE, &id, "");
            rows.push(r);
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
            if mode == "client" {
                r.insert("subtitle".into(), json!("Play it in Moonlight on this device, once Moonlight is paired with this PC too."));
            } else {
                r.insert("route".into(), json!(format!("/page/{PAGE_PLAY}?item={}&of={}&name={}", h.id, a.id, escape(&a.title))));
            }
            if a.is_desktop { desktops.push(r) } else { games.push(r) }
        }
        games.extend(desktops);
        games
    }
}
