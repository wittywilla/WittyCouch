// SPDX-License-Identifier: AGPL-3.0-or-later
//
// WittyCouch - Play the games on any PC running Sunshine, in your browser.
// Copyright (C) 2026 WittyWilla and contributors
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published
// by the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program. If not, see <https://www.gnu.org/licenses/>.

//! WittyCouch, a module for WittyMediaServer (module API 7): play the games on a game PC in the
//! browser and the apps. A person keeps their own list of PCs, pairs each once, and streams from
//! it: the PC's video and sound arrive through the stream library (`wittycouch_host`) and go on to
//! the browser over WebRTC (`relay`), and what the person presses goes back. The page that plays
//! is the module's view `play`; the list of PCs and each PC's page are screens (screens.json),
//! drawn by every app from the sources and commands here.

mod app;
mod apps;
mod commands;
mod fail;
mod hosts;
mod routes;
mod settings;
mod shared;
mod sources;
mod store;
mod streams;
#[cfg(test)]
mod tests;

use wittycouch::{play, relay, starts};

// One thread is enough for work that is mostly waiting, and it keeps the module small.
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let src = |name: &'static str| move |cx, req| routes::source(cx, name, req);
    let cmd = |name: &'static str| move |cx, req| commands::run(cx, name, req);
    let m = witty::Module::new()
        .routes(routes::router())
        .busy(routes::busy)
        .event(witty::events::USER_DELETED, routes::user_deleted)
        .uninstall(routes::uninstall)
        .feature("games.ownpcs", "list", |cx, _| routes::shared_games(cx))
        .feature("games.ownpcs", "art", routes::shared_art);
    let m = sources::ALL.into_iter().fold(m, |m, name| m.source(name.strip_prefix("wittycouch.").unwrap_or(name), src(name)));
    commands::NAMES.into_iter().fold(m, |m, name| m.command(name, cmd(name))).run().await
}
