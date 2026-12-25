// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The shared feature `games.ownpcs`: the games on a person's own PCs, for another module to show beside its own.
//! Only the person asking and only what this module's own rules give them. A PC that doesn't answer keeps the games
//! it listed last, so they stay where they were. A PC's desktop is left out: it is no game.

use crate::{
    app::{App, PcApp},
    settings::{Settings, Who},
    sources::{PAGE_HOST, PAGE_PLAY, state_word},
    store::PcHost,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};

/// How long one PC's list of games is waited for.
const LIST_WAIT: Duration = Duration::from_secs(2);

impl App {
    fn list_path(&self, user: &str, host: i64) -> PathBuf {
        self.dir.join("lists").join(format!("{}-h{host}.json", crate::app::folder_of(user)))
    }

    /// Forgets the kept list of one PC.
    pub fn remove_list(&self, user: &str, host: i64) {
        let _ = std::fs::remove_file(self.list_path(user, host));
    }

    /// Forgets the kept lists of one person's PCs.
    pub fn remove_user_lists(&self, user: &str) {
        let prefix = format!("{}-h", crate::app::folder_of(user));
        let Ok(rd) = std::fs::read_dir(self.dir.join("lists")) else { return };
        for f in rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&prefix)) {
            let _ = std::fs::remove_file(f.path());
        }
    }

    /// What a PC offers now, or what it offered last when it doesn't answer in time.
    async fn games_of(&self, who: &Who, set: &Settings, h: &PcHost, up: bool) -> Vec<PcApp> {
        let at = self.list_path(&who.id, h.id);
        if up && let Ok(Ok(apps)) = tokio::time::timeout(LIST_WAIT, self.apps_of(who, set, h, false)).await {
            let kept: Vec<Value> = apps.iter().map(|a| json!([a.id, a.title, a.has_art, a.is_desktop])).collect();
            if let Some(dir) = at.parent() {
                let _ = tokio::fs::create_dir_all(dir).await;
                let _ = tokio::fs::write(&at, Value::Array(kept).to_string()).await;
            }
            return apps;
        }
        let Ok(text) = tokio::fs::read(&at).await else { return Vec::new() };
        let Ok(kept) = serde_json::from_slice::<Vec<(i64, String, bool, bool)>>(&text) else { return Vec::new() };
        kept.into_iter().map(|(id, title, has_art, is_desktop)| PcApp { id, title, has_art, is_desktop }).collect()
    }

    /// `games.ownpcs` `list`: the games on this person's PCs, and how many PCs that is.
    pub async fn shared_games(self: &Arc<Self>, who: &Who, set: &Settings) -> Value {
        let (mut games, mut pcs) = (Vec::new(), 0);
        if who.allowed(set) {
            for v in self.pcs_known(who, set).await {
                let Some(h) = self.store.host_of(&who.id, v.id) else { continue };
                if h.cert.is_empty() {
                    continue;
                }
                pcs += 1;
                let up = matches!(v.state.as_str(), "online" | "busy");
                for a in self.games_of(who, set, &h, up).await.into_iter().filter(|a| !a.is_desktop) {
                    let id = format!("{}-{}", h.id, a.id);
                    let playable = set.media_port.is_some();
                    let mut g = json!({
                        "id": id, "title": a.title, "pc": h.name, "state": state_word(&v),
                        "running": v.state == "busy" && v.current_game.as_deref() == Some(a.title.as_str()),
                        "page": if playable { PAGE_PLAY } else { PAGE_HOST },
                        "params": if playable {
                            json!({ "item": h.id.to_string(), "of": a.id.to_string(), "name": a.title })
                        } else {
                            json!({ "item": h.id.to_string(), "name": h.name })
                        },
                    });
                    if a.has_art {
                        g["cover"] = json!(id);
                    }
                    games.push(g);
                }
            }
        }
        json!({ "games": games, "pcs": pcs })
    }

    /// `games.ownpcs` `art`: one game's picture, by the id `list` gave.
    pub async fn shared_art(&self, who: &Who, set: &Settings, id: &str) -> crate::fail::Res<Value> {
        let (host, app) = id.split_once('-').ok_or_else(|| crate::fail::Fail::new(404, "no artwork"))?;
        let art = self.art(who, set, host, app).await?;
        Ok(json!({ "type": art.content_type, "data": STANDARD.encode(art.data) }))
    }
}
