// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game that is on its way: what a person is waiting for (the PC waking, then the game starting),
//! and a way to give it up. Playing on a sleeping PC wakes it and then starts, in one step, so
//! this is the part both modules (WittyCouch and WittyRigs) share. Nothing here knows a module's own
//! errors: the wait ends in a [`Waited`] each module words for its own people.

use serde::Serialize;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use wittycouch_gamestream::{CancelToken, Client, Error, Info};

/// What a start is waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// The PC was sent a wake-up signal and hasn't answered yet.
    Waking,
    /// The PC answers, and the game is being started on it.
    Starting,
}

/// How long a sleeping PC is waited for, and how often it is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wait {
    /// Between questions to a PC that was woken.
    pub every: Duration,
    /// The longest a sleeping PC is waited for.
    pub limit: Duration,
}

impl Default for Wait {
    fn default() -> Self {
        Self { every: Duration::from_secs(3), limit: Duration::from_secs(120) }
    }
}

/// Why a start didn't get as far as asking the PC to start the game.
#[derive(Debug, PartialEq, Eq)]
pub enum Waited {
    /// The person gave it up, or started another.
    Cancelled,
    /// The PC didn't wake in time.
    TimedOut,
    /// The PC answered with something other than "asleep".
    Failed(Error),
}

struct Entry {
    id: u64,
    phase: Phase,
    cancel: CancelToken,
}

#[derive(Default)]
struct Inner {
    next: u64,
    by_user: HashMap<String, Entry>,
}

/// Every person's start in progress: one each, as one stream each is all anyone has.
#[derive(Default)]
pub struct Starts(Mutex<Inner>);

impl Starts {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A person starts a game. One already on its way for them is cancelled: they have moved on.
    pub fn begin(self: &Arc<Self>, user: &str) -> Start {
        let mut g = self.lock();
        g.next += 1;
        let (id, cancel) = (g.next, CancelToken::new());
        if let Some(old) = g.by_user.insert(user.to_owned(), Entry { id, phase: Phase::Starting, cancel: cancel.clone() }) {
            old.cancel.cancel();
        }
        Start { starts: self.clone(), user: user.to_owned(), id, cancel }
    }

    /// What a person's start is waiting for, if one is on its way.
    pub fn phase(&self, user: &str) -> Option<Phase> {
        self.lock().by_user.get(user).map(|e| e.phase)
    }

    /// Gives a person's start up, and waits (a moment) until it has let go, so the person can start
    /// again at once. Whether there was one to give up.
    pub async fn cancel(&self, user: &str) -> bool {
        let found = self.lock().by_user.get(user).map(|e| e.cancel.cancel()).is_some();
        for _ in 0..40 {
            if self.phase(user).is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        found
    }
}

/// One start on its way, until it is dropped.
pub struct Start {
    starts: Arc<Starts>,
    user: String,
    id: u64,
    cancel: CancelToken,
}

impl Start {
    fn set(&self, phase: Phase) {
        if let Some(e) = self.starts.lock().by_user.get_mut(&self.user).filter(|e| e.id == self.id) {
            e.phase = phase;
        }
    }

    /// Whether it was given up, or replaced by a later start.
    pub fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Asks the PC how it is. A PC that doesn't answer is woken with `wake` (which says whether the
    /// signal could be sent: a PC with no MAC address can't be woken, so it is "asleep" as before)
    /// and asked again every `wait.every` until it answers or `wait.limit` has gone. Anything else
    /// it says (not paired, another certificate) ends the wait at once.
    pub async fn awake(&self, client: &Client, wait: Wait, wake: impl FnOnce() -> bool) -> Result<Info, Waited> {
        match client.status().await {
            Ok(info) => return Ok(info),
            Err(Error::NoAnswer) => {}
            Err(e) => return Err(Waited::Failed(e)),
        }
        if !wake() {
            return Err(Waited::Failed(Error::NoAnswer));
        }
        self.set(Phase::Waking);
        let deadline = tokio::time::Instant::now() + wait.limit;
        loop {
            tokio::select! {
                () = self.cancel.cancelled() => return Err(Waited::Cancelled),
                () = tokio::time::sleep_until(deadline.min(tokio::time::Instant::now() + wait.every)) => {}
            }
            // A PC whose network is up and whose streaming app isn't yet is still on its way.
            match client.status().await {
                Ok(info) => {
                    self.set(Phase::Starting);
                    return if self.cancelled() { Err(Waited::Cancelled) } else { Ok(info) };
                }
                Err(Error::NoAnswer | Error::Refused) => {}
                Err(e) => return Err(Waited::Failed(e)),
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(Waited::TimedOut);
            }
        }
    }
}

impl Drop for Start {
    fn drop(&mut self) {
        let mut g = self.starts.lock();
        if g.by_user.get(&self.user).is_some_and(|e| e.id == self.id) {
            g.by_user.remove(&self.user);
        }
    }
}
