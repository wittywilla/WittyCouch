// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a PC offers: its games, and a picture of each, kept in the module's data folder.

use crate::{
    app::{APPS_LIFE, App, MAX_APP_ART, MAX_APPS, PcApp},
    fail::{Fail, Res},
    hosts::connect_message,
    settings::{Settings, Who},
    store::PcHost,
};
use futures_util::{StreamExt, stream};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::PathBuf, time::Instant};

/// Apps that hand over the whole computer rather than a game.
pub fn desktop_like(title: &str) -> bool {
    const WORDS: [&str; 7] = ["desktop", "terminal", "powershell", "command prompt", "cmd", "file explorer", "task manager"];
    let t = title.to_lowercase();
    WORDS.iter().any(|w| {
        t.match_indices(w).any(|(i, _)| {
            let word = |c: char| c.is_alphanumeric() || c == '_';
            let before = t[..i].chars().next_back().is_none_or(|c| !word(c));
            let after = t[i + w.len()..].chars().next().is_none_or(|c| !word(c));
            before && after
        })
    })
}

/// A picture as it is served: nothing but a picture, as the bytes came from somebody else's computer.
pub struct Art {
    /// The bytes.
    pub data: Vec<u8>,
    /// image/png or image/jpeg.
    pub content_type: &'static str,
}

impl App {
    fn art_dir(&self) -> PathBuf {
        self.dir.join("art")
    }

    /// Where one game's picture is kept.
    pub fn art_path(&self, user: i64, host: i64, app: i64) -> PathBuf {
        self.art_dir().join(format!("u{user}-h{host}-{app}.img"))
    }

    fn art_files(&self, prefix: &str) -> Vec<PathBuf> {
        let Ok(rd) = std::fs::read_dir(self.art_dir()) else { return Vec::new() };
        rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(prefix)).map(|e| e.path()).collect()
    }

    /// Removes the pictures of what a PC no longer lists, as those numbers are the PC's to choose:
    /// one that keeps changing them could otherwise fill the disk.
    fn drop_old_art(&self, user: i64, host: i64, keep: &[i64]) {
        let kept: Vec<PathBuf> = keep.iter().map(|a| self.art_path(user, host, *a)).collect();
        for f in self.art_files(&format!("u{user}-h{host}-")) {
            if !kept.contains(&f) {
                let _ = std::fs::remove_file(f);
            }
        }
    }

    /// Removes every picture of one PC.
    pub fn remove_art(&self, user: i64, host: i64) {
        for f in self.art_files(&format!("u{user}-h{host}-")) {
            let _ = std::fs::remove_file(f);
        }
    }

    /// Removes every picture of one person's PCs.
    pub fn remove_user_art(&self, user: i64) {
        for f in self.art_files(&format!("u{user}-h")) {
            let _ = std::fs::remove_file(f);
        }
    }

    /// What a paired PC offers, kept for a while; `fresh` reads it again.
    pub async fn apps_of(&self, who: &Who, set: &Settings, h: &PcHost, fresh: bool) -> Res<Vec<PcApp>> {
        if !fresh
            && let Some((at, apps)) = self.st().apps.get(&h.id)
            && at.elapsed() < APPS_LIFE
        {
            return Ok(apps.clone());
        }
        let client = self.client(who, set, h, true).await?;
        let mut list = client.apps().await.map_err(|e| {
            let st = crate::app::state_for(!h.cert.is_empty(), Err(e));
            Fail::new(502, st.message)
        })?;
        list.truncate(MAX_APPS);
        tokio::fs::create_dir_all(self.art_dir()).await.map_err(|e| Fail::new(500, e.to_string()))?;
        let sums: Vec<Option<[u8; 32]>> = stream::iter(list.iter().cloned())
            .map(|app| {
                let client = &client;
                async move {
                    let dst = self.art_path(who.id, h.id, app.id);
                    // A picture already kept is used again: they hardly ever change, and asking for
                    // every one each time the list is read again keeps the PC busy. A fresh list reads them.
                    if !fresh
                        && let Ok(data) = tokio::fs::read(&dst).await
                        && !data.is_empty()
                        && data.len() <= MAX_APP_ART
                    {
                        return Some(Sha256::digest(&data).into());
                    }
                    let (data, _) = client.app_image(app.id).await.ok()?;
                    if data.is_empty() || data.len() > MAX_APP_ART {
                        return None;
                    }
                    // Written beside it and moved into place: two lists read at once write the same
                    // picture, and a half-written one would be served, and kept by browsers for an hour.
                    let tmp = dst.with_extension(format!("tmp{}", std::process::id()));
                    if tokio::fs::write(&tmp, &data).await.is_ok() && tokio::fs::rename(&tmp, &dst).await.is_err() {
                        let _ = tokio::fs::remove_file(&tmp).await;
                    }
                    Some(Sha256::digest(&data).into())
                }
            })
            .buffered(4)
            .collect()
            .await;
        // The PC answers with one default picture for any app without its own: a picture several
        // apps share counts as none.
        let mut seen: HashMap<[u8; 32], usize> = HashMap::new();
        for s in sums.iter().flatten() {
            *seen.entry(*s).or_default() += 1;
        }
        let out: Vec<PcApp> = list
            .iter()
            .zip(&sums)
            .map(|(a, s)| PcApp {
                id: a.id,
                title: a.title.clone(),
                has_art: s.is_some_and(|s| seen.get(&s) == Some(&1)),
                is_desktop: desktop_like(&a.title),
            })
            .collect();
        let ids: Vec<i64> = list.iter().map(|a| a.id).collect();
        self.drop_old_art(who.id, h.id, &ids);
        self.st().apps.insert(h.id, (Instant::now(), out.clone()));
        Ok(out)
    }

    /// GET /hosts/{id}/apps: what a paired PC offers.
    pub async fn apps(&self, who: &Who, set: &Settings, id: &str, fresh: bool) -> Res<Vec<PcApp>> {
        self.user(who, set)?;
        let h = self.host_for(who, id)?;
        if fresh {
            self.attempt(who)?;
        }
        self.apps_of(who, set, &h, fresh).await
    }

    /// GET /hosts/{id}/apps/{app}/art: a picture kept from the last read of the list.
    pub async fn art(&self, who: &Who, set: &Settings, id: &str, app: &str) -> Res<Art> {
        self.user(who, set)?;
        let h = self.host_for(who, id)?;
        let app: i64 = app.parse().map_err(|_| Fail::new(400, "bad app"))?;
        let data = tokio::fs::read(self.art_path(who.id, h.id, app)).await.map_err(|_| Fail::new(404, "no artwork"))?;
        let content_type = if data.len() > 3 && data[0] == 0xff && data[1] == 0xd8 { "image/jpeg" } else { "image/png" };
        Ok(Art { data, content_type })
    }
}

/// The message for a PC that can't be read, for tests of what a person is told.
pub fn unreadable(who: &Who, e: &wittycouch_gamestream::Error) -> String {
    connect_message(who, e)
}
