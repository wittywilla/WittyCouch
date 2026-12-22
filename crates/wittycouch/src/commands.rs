// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The page commands (`wittycouch:<name>`, module API `uiCommand`): what the buttons of the Game PCs pages do,
//! as the person looking. Each answers 200 with an SDUI Answer: `Answer::refresh()` when there is nothing more
//! to say, and `errors` (by control name) when the address a form was given can't be kept.

use crate::{
    fail::Fail,
    routes::{app, settings_of},
    settings::Who,
};
use serde_json::Value;
use witty::{Answer, Cx, Problem, module::CommandRequest};

/// The names a page's commands have, as the module registers them.
pub const NAMES: [&str; 8] =
    ["host.add", "host.wake", "host.quit", "host.pair", "host.pairCancel", "host.remove", "apps.refresh", "apps.desktop"];

fn problem(f: Fail) -> Problem {
    f.problem()
}

/// Runs one command, named without the module's prefix.
pub async fn run(cx: Cx, name: &'static str, q: CommandRequest) -> Result<Answer, Problem> {
    let who = cx.person().map(Who::of).ok_or_else(|| Problem::new(401, "unauthorized", "Sign in first", ""))?;
    let a = app().map_err(problem)?;
    let set = settings_of(&cx).await;
    let item = q.item.clone().unwrap_or_default();
    match name {
        "host.add" => {
            let address =
                if item.is_empty() { q.params.get("address").and_then(Value::as_str).unwrap_or_default().to_owned() } else { item };
            let name = q.params.get("name").and_then(Value::as_str).unwrap_or_default();
            match a.add(&who, &set, &address, name).await {
                Ok(_) => Ok(Answer::refresh()),
                // An address that can't be used is the address control's error: the form stays open.
                Err(f) if matches!(f.status, 400 | 502) => Ok(Answer::errors([("address", f.message)])),
                Err(f) => Err(problem(f)),
            }
        }
        "host.wake" => a.wake(&who, &set, &item).map(|_| Answer::refresh()).map_err(problem),
        "host.quit" => a.quit(&who, &set, &item).await.map(|_| Answer::refresh()).map_err(problem),
        "host.pair" => a.start_pair(&who, &set, &item).await.map(|_| Answer::refresh()).map_err(problem),
        "host.pairCancel" => a.pair_cancel(&who, &set, &item).map(|_| Answer::refresh()).map_err(problem),
        "host.remove" => a.remove(&who, &set, &item).await.map(|_| Answer::refresh()).map_err(problem),
        "apps.refresh" => a.apps(&who, &set, &item, true).await.map(|_| Answer::refresh()).map_err(problem),
        "apps.desktop" => {
            let on = q.params.get("value").and_then(Value::as_bool);
            let on = on.ok_or_else(|| Problem::new(400, "bad-request", "Say whether to show it", ""))?;
            a.show_desktop(&who, &set, on).map(|()| Answer::refresh()).map_err(problem)
        }
        other => Err(Problem::not_answered(&format!("the command {other}"))),
    }
}
