// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's files (witty.json, api.json, screens.json, settings.json) against the code that
//! serves them: the sources and commands the screens name are the ones the module answers, and
//! each command calls a route the routes document has. `witty check --strict` checks the files'
//! form; this checks that they and the code are one thing.

use crate::sources;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use witty::module::SourceRequest;

fn file(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).expect("JSON")
}

fn names(v: &Value, key: &str) -> BTreeSet<String> {
    v.as_array().unwrap().iter().map(|x| x[key].as_str().unwrap().to_owned()).collect()
}

#[test]
fn the_screens_name_the_sources_the_module_answers() {
    let ui = file("screens.json");
    let want: BTreeSet<String> = sources::ALL.map(str::to_owned).into();
    assert_eq!(names(&ui["sources"], "type"), want);
    assert_eq!(ui["module"], "wittycouch");
    let pages = names(&ui["pages"], "id");
    for p in [sources::PAGE_HOSTS, sources::PAGE_HOST, sources::PAGE_PLAY, sources::PAGE_SETTINGS] {
        assert!(pages.contains(p), "{p}");
    }
}

#[test]
fn every_command_is_a_ui_command_the_module_registers() {
    let ui = file("screens.json");
    let api = file("api.json");
    let mut ops = BTreeSet::new();
    for item in api["paths"].as_object().unwrap().values() {
        for op in item.as_object().unwrap().values() {
            ops.insert(op["operationId"].as_str().unwrap().to_owned());
        }
    }
    let want: BTreeSet<String> = [
        sources::CMD_ADD,
        sources::CMD_WAKE,
        sources::CMD_QUIT,
        sources::CMD_PAIR,
        sources::CMD_PAIR_CANCEL,
        sources::CMD_REMOVE,
        sources::CMD_APPS_REFRESH,
        sources::CMD_DESKTOP,
    ]
    .map(str::to_owned)
    .into();
    assert_eq!(names(&ui["commands"], "op"), want);
    // No command calls a route: each is a uiCommand with a handler under its name, and no op is a route's.
    for c in ui["commands"].as_array().unwrap() {
        assert!(c.get("call").is_none() && c.get("path").is_none() && c.get("method").is_none(), "{c}");
        let name = c["op"].as_str().unwrap().strip_prefix("wittycouch:").expect("the module's prefix");
        assert!(crate::commands::NAMES.contains(&name), "{name}");
        assert!(!ops.contains(c["op"].as_str().unwrap()), "{c}");
    }
    assert_eq!(ui["commands"].as_array().unwrap().len(), crate::commands::NAMES.len());
    // The routes of the router are the paths of the document.
    let mut paths: BTreeSet<&str> = api["paths"].as_object().unwrap().keys().map(String::as_str).collect();
    for p in [
        "/status",
        "/find",
        "/hosts",
        "/hosts/{id}",
        "/hosts/{id}/pair",
        "/hosts/{id}/apps",
        "/hosts/{id}/apps/refresh",
        "/hosts/{id}/apps/{app}/art",
        "/hosts/{id}/apps/{app}/play",
        "/hosts/{id}/wake",
        "/hosts/{id}/quit",
        "/start",
        "/sessions/{sid}",
        "/sessions/{sid}/webrtc",
    ] {
        assert!(paths.remove(p), "{p} is not documented");
    }
    assert!(paths.is_empty(), "documented but not served: {paths:?}");
}

#[test]
fn the_manifest_matches_what_the_module_needs() {
    let m = file("witty.json");
    assert_eq!((m["id"].as_str(), m["api"].as_str()), (Some("wittycouch"), Some("7")));
    let caps: Vec<&str> = m["permissions"].as_array().unwrap().iter().map(|p| p["capability"].as_str().unwrap()).collect();
    assert_eq!(caps, ["network", "network.listen.lan", "features.provide", "data"]);
    assert_eq!(m["processes"]["main"]["run"], "on-demand");
    assert_eq!(m["data"]["uninstall"], "ask");
    assert_eq!(m["views"]["play"]["features"], json!(["fullscreen", "pointer-lock", "gamepad", "autoplay"]));
    // The settings the module reads are the ones it declares, with the defaults it applies.
    let s = file("settings.json");
    let d = crate::settings::Settings::default();
    assert_eq!(s["properties"]["maxStreams"]["default"], d.max_streams);
    assert_eq!(s["properties"]["private"]["default"], d.private);
    assert_eq!(s["properties"]["customPorts"]["default"], d.custom_ports);
    assert_eq!(s["properties"]["access"]["default"], "adults");
}

#[test]
fn rows_come_in_pages() {
    let rows = |n: usize| -> Vec<_> { (0..n).map(|i| [("id".to_owned(), json!(i))].into()).collect() };
    let req =
        |cursor: Option<&str>, limit: Option<i64>| SourceRequest { cursor: cursor.map(str::to_owned), limit, ..SourceRequest::default() };
    let a = sources::page(&req(None, None), rows(5));
    assert_eq!((a.items.len(), a.next.clone(), a.total), (5, None, Some(5)));
    let a = sources::page(&req(None, Some(2)), rows(5));
    assert_eq!((a.items.len(), a.next.as_deref()), (2, Some("2")));
    let a = sources::page(&req(Some("4"), Some(2)), rows(5));
    assert_eq!((a.items.len(), a.next), (1, None));
    let a = sources::page(&req(Some("99"), None), rows(5));
    assert!(a.items.is_empty() && a.next.is_none());
}

#[tokio::test]
async fn the_screens_rows_are_the_persons_own_and_say_what_is_asked() {
    use super::{Rig, adult, adult2, fake_pc, none_req};
    let rig = Rig::new();
    let f = fake_pc().await;
    let id = rig.paired(&f, &adult()).await;
    let rows = rig.app.rows(&adult(), &rig.set, sources::HOSTS, &none_req()).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["trailing"], "Online");
    assert_eq!(rows[0]["kind"], "view");
    let theirs = rig.app.rows(&adult2(), &rig.set, sources::HOSTS, &none_req()).await;
    assert!(theirs.iter().all(|r| r["id"] == "add"), "another account's PCs: {theirs:?}");
    // A running game is said, and ending it asks first.
    f.set_running(7);
    rig.app.forget_status(id);
    let req = SourceRequest { params: [("host".to_owned(), json!(id))].into(), ..none_req() };
    let rows = rig.app.rows(&adult(), &rig.set, sources::HOST, &req).await;
    assert_eq!(rows[0]["trailing"], "Playing");
    let quit = rows.iter().find(|r| r["id"] == "quit").expect("a way to end it");
    assert!(quit["action"]["confirm"].as_str().is_some_and(|c| c.starts_with("End what's running")), "{quit:?}");
    assert_eq!(quit["action"]["op"], sources::CMD_QUIT);
    assert_eq!(quit["action"]["params"]["id"], id.to_string());
    // A TV is told to use the client app instead of a page it can't show.
    let req = SourceRequest { params: [("host".to_owned(), json!(id)), ("mode".to_owned(), json!("client"))].into(), ..none_req() };
    let rows = rig.app.rows(&adult(), &rig.set, sources::APPS, &req).await;
    assert!(rows.iter().any(|r| r["id"] == "refresh" && r["action"]["op"] == sources::CMD_APPS_REFRESH), "{rows:?}");
    let rows: Vec<_> = rows.into_iter().filter(|r| r["id"] != "refresh" && r["id"] != "desktop").collect();
    assert!(rows.iter().all(|r| r.get("route").is_none() && r["subtitle"].as_str().unwrap().contains("Moonlight")), "{rows:?}");
    // The one that is running is said.
    assert!(rows.iter().any(|r| r["id"] == "app-7" && r["trailing"] == "Running"), "{rows:?}");
}

#[test]
fn a_pc_page_waits_for_a_wake_up_and_offers_again_when_it_is_late() {
    use crate::sources::{Wake, wake_step};
    use std::time::Duration;
    let late = Duration::from_secs(120);
    let s = |secs| Some(Duration::from_secs(secs));
    assert_eq!(wake_step(true, "asleep", None, late), Wake::Offer("Wake it up"));
    assert_eq!(wake_step(true, "asleep", s(5), late), Wake::Waiting);
    assert_eq!(wake_step(true, "asleep", s(119), late), Wake::Waiting);
    assert_eq!(wake_step(true, "asleep", s(120), late), Wake::Offer("Try again"));
    // Once it answers, the old signal is not mentioned.
    assert_eq!(wake_step(true, "online", s(5), late), Wake::Offer("Wake it up"));
    assert_eq!(wake_step(false, "asleep", s(5), late), Wake::Nothing);
}

#[test]
fn each_platform_is_told_where_to_get_its_client_app() {
    let ui = file("screens.json");
    let host = ui["pages"].as_array().unwrap().iter().find(|p| p["id"] == sources::PAGE_HOST).unwrap();
    for (section, os) in [("install-android", "android"), ("install-ios", "ios"), ("install-tvos", "tvos")] {
        let s = host["sections"].as_array().unwrap().iter().find(|s| s["id"] == section).expect(section);
        assert_eq!(s["source"]["os"], os);
        assert!(s["when"]["platform"].as_array().unwrap().iter().any(|p| p == os));
        let rows = sources::install_rows(os);
        assert_eq!(rows.len(), 1);
        let url = rows[0]["action"]["url"].as_str().unwrap();
        assert!(url.starts_with("https://") && rows[0]["action"]["type"] == "external", "{url}");
    }
    // Every platform the games list sends to a client app is covered, or has no app to link to.
    let covered: BTreeSet<&str> = ["android", "androidtv", "ios", "tvos"].into();
    let client = host["sections"].as_array().unwrap().iter().find(|s| s["id"] == "apps-client").unwrap();
    for p in client["when"]["platform"].as_array().unwrap() {
        let p = p.as_str().unwrap();
        assert!(covered.contains(p) || sources::install_rows(p).is_empty(), "{p}");
    }
    assert!(sources::install_rows("visionos").is_empty() && sources::install_rows("").is_empty());
}

#[test]
fn a_command_answers_with_an_answer_never_nothing() {
    let refresh = serde_json::to_value(witty::Answer::refresh()).unwrap();
    assert_eq!(refresh["refresh"], true);
    let errors = serde_json::to_value(witty::Answer::errors([("address", "Nothing answered")])).unwrap();
    assert_eq!(errors["errors"], json!({"address": "Nothing answered"}));
}

#[tokio::test]
async fn the_desktop_waits_behind_a_switch() {
    use super::{Rig, adult, adult2, fake_pc, none_req};
    let rig = Rig::new();
    let f = fake_pc().await;
    let id = rig.paired(&f, &adult()).await;
    let req = SourceRequest { params: [("host".to_owned(), json!(id))].into(), ..none_req() };
    let listed = async || {
        let rows = rig.app.rows(&adult(), &rig.set, sources::APPS, &req).await;
        let switch = rows.iter().find(|r| r["id"] == "desktop").expect("the switch").clone();
        assert_eq!(switch["control"]["type"], "switch");
        assert_eq!(switch["control"]["save"], json!({"type": "command", "op": sources::CMD_DESKTOP}));
        (switch["control"]["value"].clone(), rows.iter().filter(|r| r["id"].as_str().unwrap().starts_with("app-")).count())
    };
    let (on, without) = listed().await;
    assert_eq!(on, false, "hidden until asked for");
    rig.app.show_desktop(&adult(), &rig.set, true).unwrap();
    let (on, with) = listed().await;
    assert_eq!((on, with), (json!(true), without + 1));
    assert!(!rig.app.store.shows_desktop(&adult2().id), "each person's own");
    rig.app.show_desktop(&adult(), &rig.set, false).unwrap();
    assert_eq!(listed().await, (json!(false), without));
}

#[tokio::test]
async fn the_settings_page_saves_every_server_setting_and_is_an_administrators() {
    use super::{Rig, admin, adult, none_req};
    let rig = Rig::new();
    let rows = rig.app.rows(&admin(), &rig.set, sources::SETTINGS, &none_req()).await;
    let declared = file("settings.json");
    let want: BTreeSet<&str> = declared["properties"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, v)| v["x-witty-scope"] != "person")
        .map(|(k, _)| k.as_str())
        .collect();
    assert_eq!(rows.iter().map(|r| r["control"]["name"].as_str().unwrap()).collect::<BTreeSet<_>>(), want);
    for r in &rows {
        assert_eq!(r["control"]["save"]["op"], "settings.save", "{r:?}");
        assert_eq!(r["control"]["save"]["params"], json!({"module": "wittycouch", "page": sources::PAGE_SETTINGS, "scope": "server"}));
    }
    assert!(rig.app.rows(&adult(), &rig.set, sources::SETTINGS, &none_req()).await.is_empty());
}
