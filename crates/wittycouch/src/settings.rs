// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The settings an administrator leaves (settings.json), read from the host's answer with 0.9's
//! defaults, and who they let in.

use crate::play::PlayRequest;
use serde_json::Value;
use std::collections::BTreeMap;
use witty::module::Person;

/// Who may use game PCs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Access {
    /// Adult profiles with no limits set.
    #[default]
    Adults,
    /// Everyone, Kids and Guest profiles too.
    Everyone,
    /// Only administrators.
    Admins,
}

impl Access {
    /// The setting's word for it.
    pub fn word(self) -> &'static str {
        match self {
            Access::Adults => "adults",
            Access::Everyone => "everyone",
            Access::Admins => "admins",
        }
    }
}

/// What an administrator set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Who may use it.
    pub access: Access,
    /// PCs on this server's own network may be reached.
    pub private: bool,
    /// PCs over the internet may be reached.
    pub internet: bool,
    /// Ports other than the usual one, for people who aren't administrators.
    pub custom_ports: bool,
    /// Streams at once, 1 to 16.
    pub max_streams: usize,
    /// The UDP port the host granted for the stream's media (not a setting: `settings_of` fills it);
    /// `None` when UDP isn't granted, and games can't play in the page.
    pub media_port: Option<u16>,
    /// The address remote players are told this server has.
    pub public_ip: String,
    /// STUN servers for remote players, separated by commas or spaces.
    pub stun: String,
    /// What the person asking chose for their streams (their own settings, not an administrator's):
    /// a 0 is a choice not made, which the device's own default fills.
    pub chosen: PlayRequest,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            access: Access::Adults,
            private: true,
            internet: true,
            custom_ports: false,
            max_streams: 2,
            media_port: None,
            public_ip: String::new(),
            stun: String::new(),
            chosen: PlayRequest::default(),
        }
    }
}

/// A setting's value as text, whatever type it was written as (0.9 stored everything as text).
fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => n.as_i64().map(|n| n.to_string()).or_else(|| n.as_f64().map(|f| (f as i64).to_string())),
        Value::Bool(b) => Some(if *b { "1" } else { "0" }.into()),
        _ => None,
    }
}

fn on(values: &BTreeMap<String, Value>, key: &str, def: bool) -> bool {
    match values.get(key).and_then(text) {
        Some(s) => matches!(s.to_lowercase().as_str(), "1" | "true"),
        None => def,
    }
}

fn num(values: &BTreeMap<String, Value>, key: &str, def: i64) -> i64 {
    values.get(key).and_then(text).and_then(|s| s.trim().parse().ok()).unwrap_or(def)
}

impl Settings {
    /// The settings from the host's `values`.
    pub fn from_values(values: &BTreeMap<String, Value>) -> Self {
        let access = match values.get("access").and_then(text).as_deref() {
            Some("everyone") => Access::Everyone,
            Some("admins") => Access::Admins,
            _ => Access::Adults,
        };
        let max = num(values, "maxStreams", 2);
        Self {
            access,
            private: on(values, "private", true),
            internet: on(values, "internet", true),
            custom_ports: on(values, "customPorts", false),
            max_streams: if max < 1 { 2 } else { usize::try_from(max.min(16)).unwrap_or(2) },
            media_port: None,
            public_ip: values.get("publicIp").and_then(text).unwrap_or_default().trim().to_owned(),
            stun: values.get("stun").and_then(text).unwrap_or_default().trim().to_owned(),
            chosen: PlayRequest::default(),
        }
    }

    /// The settings the host answered: the administrator's, and the calling person's own choices.
    pub fn from_host(s: &witty::host::Settings) -> Self {
        Self { chosen: PlayRequest::chosen(s), ..Self::from_values(&s.values) }
    }

    /// The STUN servers, as written separated by commas or spaces.
    pub fn stun_servers(&self) -> Vec<String> {
        self.stun.replace(',', " ").split_whitespace().map(str::to_owned).collect()
    }
}

/// Who is asking.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Who {
    /// The person's id; 0 or less is nobody.
    pub id: i64,
    /// An administrator.
    pub admin: bool,
    /// adult, kids or guest; empty when the profile isn't known.
    pub kind: String,
    /// The profile has limits set (age, libraries, screen time).
    pub limited: bool,
}

impl Who {
    /// Who a host call says is asking.
    pub fn of(p: &Person) -> Self {
        Self { id: p.id, admin: p.admin, kind: p.profile.clone().unwrap_or_default(), limited: !p.limits.is_empty() }
    }

    /// The id as text, for logs and file names.
    pub fn id_string(&self) -> String {
        self.id.to_string()
    }

    /// Administrators always. Otherwise it is an administrator's setting, and an account with limits
    /// set on it doesn't get it by default, since a PC's desktop is outside anything those limits can reach.
    pub fn allowed(&self, s: &Settings) -> bool {
        if self.id <= 0 {
            return false;
        }
        if self.admin {
            return true;
        }
        match s.access {
            Access::Everyone => true,
            Access::Adults => (self.kind == "adult" || self.kind.is_empty()) && !self.limited,
            Access::Admins => false,
        }
    }
}
