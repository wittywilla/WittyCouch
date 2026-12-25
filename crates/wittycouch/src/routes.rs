// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The module's own routes (api.json), which the apps and the play page call as the person looking.
//! Each gets who is asking from the host's call, and the administrator's settings from the host.

use crate::{
    app::App,
    fail::{Fail, Res},
    play::{MAX_PLAY_BODY, PlayRequest},
    relay::real_launcher,
    settings::{Settings, Who},
    sources,
    store::Store,
};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};
use witty::{
    Cx,
    host::PortRangeProtocol,
    module::{Event, SourceAnswer, SourceRequest, Uninstall},
    web::{IntoResponse, Path, Query, Response, Router, StatusCode, get, header, patch, post},
};

static APP: OnceLock<Arc<App>> = OnceLock::new();
/// The note that UDP isn't granted is made once.
static UDP_NOTE: std::sync::Once = std::sync::Once::new();

/// The module's state, made the first time something needs it.
pub fn app() -> Res<Arc<App>> {
    if let Some(a) = APP.get() {
        return Ok(a.clone());
    }
    let busy = || Fail::new(503, "WittyCouch can't reach its data right now");
    let dir = witty::data().ok_or_else(|| {
        eprintln!("wittycouch: no data folder (WITTY_DATA): it needs the data capability");
        busy()
    })?;
    let store = Store::open(&dir).map_err(|e| {
        eprintln!("wittycouch: its list of PCs can't be opened: {e}");
        busy()
    })?;
    let made = App::new(dir, store, real_launcher(), crate::app::Tuning::default());
    Ok(APP.get_or_init(|| made).clone())
}

/// Whether anything is going on that nobody is waiting for.
pub fn busy() -> bool {
    APP.get().is_some_and(|a| a.busy())
}

/// The settings an administrator left.
pub async fn settings_of(cx: &Cx) -> Settings {
    let mut set = match cx.host().get_settings().await {
        Ok(s) => Settings::from_host(&s),
        Err(e) => {
            eprintln!("wittycouch: settings: {e}");
            Settings::default()
        }
    };
    match cx.host().grants().await {
        Ok(g) => {
            set.media_port = g.port("network.listen.lan", PortRangeProtocol::Udp);
            if set.media_port.is_none() {
                UDP_NOTE.call_once(|| eprintln!("wittycouch: streams: UDP isn't granted, so games can't play in the page."));
            }
        }
        Err(e) => eprintln!("wittycouch: grants: {e}"),
    }
    set
}

/// Who is asking, the settings, and the module's state.
async fn gate(cx: &Cx) -> Res<(Arc<App>, Who, Settings)> {
    let who = cx.person().map(Who::of).ok_or_else(|| Fail::new(401, "Sign in first."))?;
    Ok((app()?, who, settings_of(cx).await))
}

fn reply<T: Serialize>(status: u16, v: &T) -> Response {
    let body = serde_json::to_vec(v).unwrap_or_else(|_| br#"{"title":"The answer couldn't be written","status":500}"#.to_vec());
    let mut r = (StatusCode::from_u16(status).unwrap_or(StatusCode::OK), body).into_response();
    r.headers_mut().insert(header::CONTENT_TYPE, "application/json; charset=utf-8".parse().expect("a header value"));
    r.headers_mut().insert(header::CACHE_CONTROL, "no-store".parse().expect("a header value"));
    r
}

fn parse<T: for<'a> Deserialize<'a> + Default>(body: &Bytes, limit: usize) -> Res<T> {
    if body.len() > limit {
        return Err(Fail::new(400, "That request is too big."));
    }
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(T::default());
    }
    serde_json::from_slice(body).map_err(|e| Fail::new(400, e.to_string()))
}

/// The people who may see the credits of what this is built on.
pub fn credits() -> Value {
    json!([
        { "name": "WittyCouch", "role": "The relay in this server, and the player in your browser", "license": "AGPL-3.0-or-later", "source": "https://github.com/wittywilla/WittyCouch" },
        { "name": "WittyCouch Host", "role": "The stream library: talks to the PC, decrypts and repairs what it sends", "license": "AGPL-3.0-or-later (parts GPL-3.0)", "source": "https://github.com/wittywilla/WittyCouchHost" },
        { "name": "str0m", "role": "Carries the stream from this server to your browser", "license": "MIT OR Apache-2.0", "source": "https://github.com/algesten/str0m" },
        { "name": "Sunshine", "role": "Runs on the PC you connect to, installed by whoever owns it", "license": "GPL-3.0", "source": "https://github.com/LizardByte/Sunshine" },
    ])
}

/// What GET /status says: whether this person may use game PCs, whether the stream program is
/// ready (it is part of this one, so there is nothing separate to install and it always is), and
/// what this is built on. An administrator is told how it is set.
pub fn status_body(who: &Who, set: &Settings) -> Value {
    let mut body = json!({ "allowed": who.allowed(set), "ready": true, "credits": credits() });
    if who.admin {
        body["program"] = json!(true);
        body["access"] = json!(set.access.word());
    }
    body
}

/// GET /status
async fn status(cx: Cx) -> Result<Response, Fail> {
    let who = cx.person().map(Who::of).ok_or_else(|| Fail::new(401, "Sign in first."))?;
    Ok(reply(200, &status_body(&who, &settings_of(&cx).await)))
}

async fn find(cx: Cx) -> Result<Response, Fail> {
    let (a, who, set) = gate(&cx).await?;
    Ok(reply(200, &a.find_route(&who, &set).await?))
}

async fn hosts(cx: Cx) -> Result<Response, Fail> {
    let (a, who, set) = gate(&cx).await?;
    Ok(reply(200, &a.hosts(&who, &set).await?))
}

#[derive(Deserialize, Default)]
struct AddBody {
    #[serde(default)]
    address: String,
    #[serde(default)]
    name: String,
}

async fn add(cx: Cx, body: Bytes) -> Result<Response, Fail> {
    let (a, who, set) = gate(&cx).await?;
    a.user(&who, &set)?;
    let b: AddBody = parse(&body, 64 << 10)?;
    Ok(reply(201, &a.add(&who, &set, &b.address, &b.name).await?))
}

#[derive(Deserialize, Default)]
struct RenameBody {
    #[serde(default)]
    name: String,
}

async fn rename(cx: Cx, Path(id): Path<String>, body: Bytes) -> Result<Response, Fail> {
    let (a, who, set) = gate(&cx).await?;
    a.user(&who, &set)?;
    a.host_for(&who, &id)?;
    let b: RenameBody = parse(&body, 64 << 10)?;
    Ok(reply(200, &a.rename(&who, &set, &id, &b.name).await?))
}

async fn remove(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, set) = gate(&cx).await?;
    Ok(reply(200, &a.remove(&who, &set, &id).await?))
}

async fn pair(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, set) = gate(&cx).await?;
    Ok(reply(200, &a.start_pair(&who, &set, &id).await?))
}

async fn pair_status(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, set) = gate(&cx).await?;
    Ok(reply(200, &a.pair_status(&who, &set, &id)?))
}

async fn pair_cancel(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, set) = gate(&cx).await?;
    Ok(reply(200, &a.pair_cancel(&who, &set, &id)?))
}

#[derive(Deserialize, Default)]
struct FreshQuery {
    #[serde(default)]
    fresh: String,
}

async fn apps(cx: Cx, Path(id): Path<String>, Query(q): Query<FreshQuery>) -> Result<Response, Fail> {
    let (a, who, set) = gate(&cx).await?;
    Ok(reply(200, &a.apps(&who, &set, &id, !q.fresh.is_empty()).await?))
}

async fn apps_refresh(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, set) = gate(&cx).await?;
    Ok(reply(200, &a.apps(&who, &set, &id, true).await?))
}

async fn art(cx: Cx, Path((id, app)): Path<(String, String)>) -> Result<Response, Fail> {
    let (a, who, set) = gate(&cx).await?;
    let art = a.art(&who, &set, &id, &app).await?;
    let mut r = (StatusCode::OK, art.data).into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, art.content_type.parse().expect("a header value"));
    h.insert("x-content-type-options", "nosniff".parse().expect("a header value"));
    h.insert("content-security-policy", "default-src 'none'".parse().expect("a header value"));
    h.insert(header::CACHE_CONTROL, "private, max-age=3600".parse().expect("a header value"));
    Ok(r)
}

async fn play(cx: Cx, Path((id, app)): Path<(String, String)>, body: Bytes) -> Result<Response, Fail> {
    let (a, who, set) = gate(&cx).await?;
    a.user(&who, &set)?;
    a.host_for(&who, &id)?;
    let q: PlayRequest = parse::<PlayRequest>(&body, MAX_PLAY_BODY)?.or_chosen(set.chosen).for_device(cx.device());
    Ok(reply(200, &a.play(&who, &set, &id, &app, q).await?))
}

async fn wake(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, set) = gate(&cx).await?;
    Ok(reply(200, &a.wake(&who, &set, &id)?))
}

async fn start_progress(cx: Cx) -> Result<Response, Fail> {
    let who = cx.person().map(Who::of).ok_or_else(|| Fail::new(401, "Sign in first."))?;
    Ok(reply(200, &app()?.start_progress(&who)))
}

async fn start_cancel(cx: Cx) -> Result<Response, Fail> {
    let who = cx.person().map(Who::of).ok_or_else(|| Fail::new(401, "Sign in first."))?;
    Ok(reply(200, &app()?.start_cancel(&who).await))
}

async fn quit(cx: Cx, Path(id): Path<String>) -> Result<Response, Fail> {
    let (a, who, set) = gate(&cx).await?;
    Ok(reply(200, &a.quit(&who, &set, &id).await?))
}

async fn session(cx: Cx, Path(sid): Path<String>) -> Result<Response, Fail> {
    let who = cx.person().map(Who::of).ok_or_else(|| Fail::new(401, "Sign in first."))?;
    Ok(reply(200, &app()?.session(&who, &sid)?))
}

#[derive(Deserialize, Default)]
struct OfferBody {
    #[serde(default)]
    sdp: String,
}

async fn webrtc(cx: Cx, Path(sid): Path<String>, body: Bytes) -> Result<Response, Fail> {
    let who = cx.person().map(Who::of).ok_or_else(|| Fail::new(401, "Sign in first."))?;
    let b: OfferBody = parse(&body, (256 << 10) + 1024).map_err(|_| Fail::new(400, "That offer couldn't be read."))?;
    let a = app()?;
    a.stream_for(&who, &sid)?;
    Ok(reply(200, &json!({ "sdp": a.webrtc(&who, &sid, &b.sdp).await? })))
}

#[derive(Deserialize, Default)]
struct QuitQuery {
    #[serde(default)]
    quit: String,
}

async fn end(cx: Cx, Path(sid): Path<String>, Query(q): Query<QuitQuery>) -> Result<Response, Fail> {
    let who = cx.person().map(Who::of).ok_or_else(|| Fail::new(401, "Sign in first."))?;
    Ok(reply(200, &app()?.end(&who, &sid, q.quit == "1").await?))
}

/// The routes of `api.json`.
pub fn router() -> Router {
    Router::new()
        .route("/status", get(status))
        .route("/find", get(find))
        .route("/hosts", get(hosts).post(add))
        .route("/hosts/{id}", patch(rename).delete(remove))
        .route("/hosts/{id}/pair", post(pair).get(pair_status).delete(pair_cancel))
        .route("/hosts/{id}/apps", get(apps))
        .route("/hosts/{id}/apps/refresh", post(apps_refresh))
        .route("/hosts/{id}/apps/{app}/art", get(art))
        .route("/hosts/{id}/apps/{app}/play", post(play))
        .route("/hosts/{id}/wake", post(wake))
        .route("/hosts/{id}/quit", post(quit))
        .route("/start", get(start_progress).delete(start_cancel))
        .route("/sessions/{sid}", get(session).delete(end))
        .route("/sessions/{sid}/webrtc", post(webrtc))
}

/// The shared feature `games.ownpcs`: who is asked for is whoever the calling module acts for, held to this module's
/// own rules.
async fn shared_who(cx: &Cx) -> Result<(Arc<App>, Who, Settings), witty::Problem> {
    let Some(who) = cx.person().map(Who::of) else {
        return Err(witty::Problem::new(401, "WC4001", "Sign in first", "Nobody is signed in."));
    };
    let a = app().map_err(|f| f.problem())?;
    let set = settings_of(cx).await;
    Ok((a, who, set))
}

/// `games.ownpcs` `list`.
pub async fn shared_games(cx: Cx) -> Result<Value, witty::Problem> {
    let (a, who, set) = shared_who(&cx).await?;
    Ok(a.shared_games(&who, &set).await)
}

/// `games.ownpcs` `art`.
pub async fn shared_art(cx: Cx, q: Value) -> Result<Value, witty::Problem> {
    let (a, who, set) = shared_who(&cx).await?;
    a.shared_art(&who, &set, q.get("id").and_then(Value::as_str).unwrap_or_default()).await.map_err(|f| f.problem())
}

/// Gives an SDUI source its rows.
pub async fn source(cx: Cx, name: &'static str, req: SourceRequest) -> Result<SourceAnswer, witty::Problem> {
    let Some(who) = cx.person().map(Who::of) else { return Ok(SourceAnswer::default()) };
    let a = app().map_err(|f| f.problem())?;
    let set = settings_of(&cx).await;
    let rows = a.rows(&who, &set, name, &req).await;
    let mut page = sources::page(&req, rows);
    page.refresh_sec = a.asking_again(&who, name);
    Ok(page)
}

/// `user.deleted`: forgets that person's PCs, certificates and pictures.
pub async fn user_deleted(_cx: Cx, e: Event) -> Result<(), witty::Problem> {
    if let Some(user) = e.data.get("user").and_then(Value::as_str).filter(|u| !u.is_empty()) {
        app().map_err(|f| f.problem())?.forget_user(user);
    }
    Ok(())
}

/// The module is going: every stream and pairing ends.
pub async fn uninstall(_cx: Cx, _u: Uninstall) -> Result<(), witty::Problem> {
    if let Some(a) = APP.get() {
        a.stop_all();
    }
    Ok(())
}
