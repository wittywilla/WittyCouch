// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Each person's own list of game PCs, in one small JSON file in the module's data folder. A
//! person has at most 32 PCs, so the whole list lives in memory and is written (beside, then moved
//! into place) when it changes: no database, nothing to start, and a crash leaves the old file.
//! The certificate kept for a PC is the PC's own, which isn't secret: each person's key is in a
//! file of its own (`identities/`, by a digest of their id).

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// The file's name in the module's folder.
pub const FILE: &str = "pcs.json";

/// A game PC as it is stored, for one person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PcHost {
    /// Its number, unique in this module.
    pub id: i64,
    /// Whose list it is on.
    pub user: String,
    /// What the person calls it.
    pub name: String,
    /// Its address, as typed or found.
    pub address: String,
    /// The base port, 0 for the usual one.
    pub port: u16,
    /// The PC's own id, which keeps one PC from being on a list twice.
    pub uuid: String,
    /// Its hardware address, for waking it.
    #[serde(default)]
    pub mac: String,
    /// The certificate it was paired with (PEM); empty before pairing.
    #[serde(default)]
    pub cert: String,
    /// It is over the internet, not on a private network.
    #[serde(default)]
    pub public: bool,
    /// When it was added, in seconds.
    #[serde(default)]
    pub created_at: i64,
    /// When it was paired, in seconds.
    #[serde(default)]
    pub paired_at: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Data {
    #[serde(default)]
    next: i64,
    #[serde(default)]
    hosts: Vec<PcHost>,
    /// The people who asked to see a PC's desktop among its games.
    #[serde(default)]
    desktop: BTreeSet<String>,
}

/// The list of every person's PCs.
#[derive(Debug)]
pub struct Store {
    path: Option<PathBuf>,
    data: Mutex<Data>,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

impl Store {
    /// Opens (or starts) the list in `dir`.
    pub fn open(dir: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(FILE);
        let data = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{FILE}: {e}")))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Data::default(),
            Err(e) => return Err(e),
        };
        Ok(Self { path: Some(path), data: Mutex::new(data) })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Data> {
        self.data.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn save(&self, d: &Data) -> io::Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(d)?)?;
        std::fs::rename(&tmp, path)
    }

    /// A person's PCs, by name without regard to case.
    pub fn hosts_of(&self, user: &str) -> Vec<PcHost> {
        let mut v: Vec<PcHost> = self.lock().hosts.iter().filter(|h| h.user == user).cloned().collect();
        v.sort_by_key(|h| (h.name.to_lowercase(), h.id));
        v
    }

    /// One of a person's PCs. Someone else's is none.
    pub fn host_of(&self, user: &str, id: i64) -> Option<PcHost> {
        self.lock().hosts.iter().find(|h| h.id == id && h.user == user).cloned()
    }

    /// How many PCs a person has.
    pub fn count(&self, user: &str) -> usize {
        self.lock().hosts.iter().filter(|h| h.user == user).count()
    }

    /// Adds a PC, or, when the person has this PC (by its own id) already, updates where it is.
    pub fn upsert(&self, user: &str, name: &str, address: &str, port: u16, uuid: &str, public: bool) -> io::Result<PcHost> {
        let mut d = self.lock();
        let found = d.hosts.iter().position(|h| h.user == user && h.uuid.eq_ignore_ascii_case(uuid));
        let host = match found {
            Some(i) => {
                let h = &mut d.hosts[i];
                h.address = address.into();
                h.port = port;
                h.public = public;
                h.clone()
            }
            None => {
                d.next += 1;
                let h = PcHost {
                    id: d.next,
                    user: user.to_owned(),
                    name: name.into(),
                    address: address.into(),
                    port,
                    uuid: uuid.into(),
                    mac: String::new(),
                    cert: String::new(),
                    public,
                    created_at: now(),
                    paired_at: 0,
                };
                d.hosts.push(h.clone());
                h
            }
        };
        self.save(&d)?;
        Ok(host)
    }

    fn edit(&self, id: i64, f: impl FnOnce(&mut PcHost)) -> io::Result<()> {
        let mut d = self.lock();
        if let Some(h) = d.hosts.iter_mut().find(|h| h.id == id) {
            f(h);
            self.save(&d)?;
        }
        Ok(())
    }

    /// Renames a PC.
    pub fn rename(&self, id: i64, name: &str) -> io::Result<()> {
        self.edit(id, |h| h.name = name.into())
    }

    /// Keeps the hardware address a PC told.
    pub fn set_mac(&self, id: i64, mac: &str) -> io::Result<()> {
        self.edit(id, |h| h.mac = mac.into())
    }

    /// Keeps the certificate a PC was paired with.
    pub fn set_cert(&self, id: i64, cert: &str) -> io::Result<()> {
        self.edit(id, |h| {
            h.cert = cert.into();
            h.paired_at = now();
        })
    }

    /// Forgets a PC.
    pub fn remove(&self, id: i64) -> io::Result<()> {
        let mut d = self.lock();
        d.hosts.retain(|h| h.id != id);
        self.save(&d)
    }

    /// Whether a person asked to see a PC's desktop among its games.
    pub fn shows_desktop(&self, user: &str) -> bool {
        self.lock().desktop.contains(user)
    }

    /// Keeps what a person asked about the desktop.
    pub fn set_shows_desktop(&self, user: &str, on: bool) -> io::Result<()> {
        let mut d = self.lock();
        let changed = if on { d.desktop.insert(user.to_owned()) } else { d.desktop.remove(user) };
        if changed { self.save(&d) } else { Ok(()) }
    }

    /// Forgets every PC and choice of a person, answering the PCs' numbers.
    pub fn forget_user(&self, user: &str) -> io::Result<Vec<i64>> {
        let mut d = self.lock();
        let ids = d.hosts.iter().filter(|h| h.user == user).map(|h| h.id).collect();
        d.hosts.retain(|h| h.user != user);
        d.desktop.remove(user);
        self.save(&d)?;
        Ok(ids)
    }
}
