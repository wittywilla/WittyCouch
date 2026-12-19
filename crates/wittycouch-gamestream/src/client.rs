// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game PC, as seen from this server: who it is, what it offers, and starting it.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::address::Policy;
use crate::error::{Error, Result};
use crate::http::{QUESTION_TIMEOUT, Request, Response, Security, Target, send};
use crate::identity::{Identity, pem_decode};
use crate::util::{Ctx, Query, clip, hex_encode, random};
use crate::xml;

/// The default base port. Every other port moves with the base.
pub const DEFAULT_PORT: u16 = 47989;
/// The HTTPS port is this far from the base.
pub(crate) const OFFSET_HTTPS: i32 = -5;
/// The PC's own web interface is this far from the base.
pub(crate) const OFFSET_WEB: i32 = 1;

pub(crate) const MAX_ANSWER: usize = 4 << 20; // an app list with many games
pub(crate) const MAX_IMAGE: usize = 8 << 20; // box art
pub(crate) const LAUNCH_TIMEOUT: Duration = Duration::from_secs(40);

/// One PC running the server, and how to reach it. Once a certificate is pinned, nothing else is
/// accepted on the encrypted ports, whatever the network says.
#[derive(Clone, Debug, Default)]
pub struct Client {
    address: String,
    port: u16,
    identity: Option<Arc<Identity>>,
    cert: Vec<u8>,
    policy: Policy,
}

impl Client {
    /// A client for the PC at `address` (a name or IP, no port) on the default ports.
    pub fn new(address: impl Into<String>) -> Self {
        Client { address: address.into(), ..Default::default() }
    }
    /// Sets the base port; 0 means the default.
    pub fn with_port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }
    /// Sets the identity shown to the PC.
    pub fn with_identity(mut self, identity: Arc<Identity>) -> Self {
        self.identity = Some(identity);
        self
    }
    /// Sets the certificate pinned at pairing, in PEM form.
    pub fn with_pinned_cert(mut self, pem: impl Into<Vec<u8>>) -> Self {
        self.cert = pem.into();
        self
    }
    /// Sets which addresses may be connected to.
    pub fn with_policy(mut self, policy: Policy) -> Self {
        self.policy = policy;
        self
    }
    /// Pins a certificate, in PEM form, such as the one pairing returned.
    pub fn set_pinned_cert(&mut self, pem: impl Into<Vec<u8>>) {
        self.cert = pem.into();
    }
    pub(crate) fn cert_is_empty(&self) -> bool {
        self.cert.is_empty()
    }
    pub(crate) fn pinned_pem(&self) -> &[u8] {
        &self.cert
    }
    /// The certificate pinned at pairing, in PEM form (empty before pairing).
    pub fn pinned_cert(&self) -> &[u8] {
        &self.cert
    }
    /// Takes the certificate the PC's web interface shows, trusting it blindly, so a test can
    /// type a PIN into a PC it owns before it has paired. Never use it outside tests.
    #[cfg(feature = "fake")]
    pub async fn peek_web_cert(&self) -> Result<Vec<u8>> {
        crate::http::peek_cert(&self.target(self.port_at(OFFSET_WEB))).await
    }
    /// The address it was made for.
    pub fn address(&self) -> &str {
        &self.address
    }
    /// The identity it shows, if any.
    pub fn identity(&self) -> Option<&Arc<Identity>> {
        self.identity.as_ref()
    }

    pub(crate) fn base(&self) -> u16 {
        if self.port > 0 { self.port } else { DEFAULT_PORT }
    }
    pub(crate) fn port_at(&self, offset: i32) -> u16 {
        (i32::from(self.base()) + offset).clamp(1, 65535) as u16
    }

    /// The PC's own web interface.
    pub fn web_url(&self) -> String {
        let host = if self.address.contains(':') { format!("[{}]", self.address) } else { self.address.clone() };
        format!("https://{host}:{}", self.port_at(OFFSET_WEB))
    }

    pub(crate) fn target(&self, port: u16) -> Target<'_> {
        Target { host: &self.address, port, policy: self.policy }
    }

    /// What the PC expects with every question.
    pub(crate) fn params(&self) -> Query {
        let mut q = Query::default();
        q.set("uniqueid", self.identity.as_ref().map_or("0123456789ABCDEF", |i| i.id.as_str()));
        q.set("uuid", hex_encode(&random::<16>()));
        q
    }

    pub(crate) fn pinned_der(&self, pem: &[u8]) -> Result<Vec<u8>> {
        pem_decode(pem).ok_or(Error::CertChanged)
    }

    /// One question over plain HTTP.
    pub(crate) async fn plain(&self, ctx: &Ctx, path: &str, q: Query, limit: usize) -> Result<Vec<u8>> {
        ctx.run(async { send(&self.target(self.base()), Security::Plain, Request::get(path, q), limit).await.map(|r| r.body) }).await
    }

    /// One request over the connection pinned to `pem`, with this client's identity if `identity`.
    pub(crate) async fn pinned_request(
        &self,
        ctx: &Ctx,
        pem: &[u8],
        identity: bool,
        port: u16,
        req: Request<'_>,
        limit: usize,
    ) -> Result<Response> {
        let der = self.pinned_der(pem)?;
        let id = if identity { Some(self.identity.as_deref().ok_or(Error::NotPaired)?) } else { None };
        ctx.run(send(&self.target(port), Security::Pinned { cert_der: &der, identity: id }, req, limit)).await
    }

    /// One question over the pinned connection.
    async fn ask(&self, ctx: &Ctx, path: &str, q: Query, limit: usize) -> Result<Vec<u8>> {
        if self.cert.is_empty() {
            return Err(Error::NotPaired);
        }
        self.pinned_request(ctx, &self.cert, true, self.port_at(OFFSET_HTTPS), Request::get(path, q), limit).await.map(|r| r.body)
    }

    /// Asks over plain HTTP who this PC is. Nothing here can be trusted yet, and it says nothing
    /// that needs protecting: this is how a new PC is recognised.
    pub async fn hello(&self) -> Result<Info> {
        let ctx = Ctx::default().within(QUESTION_TIMEOUT);
        let body = self.plain(&ctx, "/serverinfo", self.params(), MAX_ANSWER).await?;
        parse_info(&body)
    }

    /// Asks a paired PC over its pinned connection, which also gives its MAC address and proves
    /// it is still the same PC, and that it still trusts this server.
    pub async fn status(&self) -> Result<Info> {
        let ctx = Ctx::default().within(QUESTION_TIMEOUT);
        let body = self.ask(&ctx, "/serverinfo", self.params(), MAX_ANSWER).await?;
        parse_info(&body)
    }

    /// Lists what the PC offers. Titles come from the PC, so they are clipped here and only ever
    /// shown as text.
    pub async fn apps(&self) -> Result<Vec<App>> {
        let ctx = Ctx::default().within(QUESTION_TIMEOUT);
        let body = self.ask(&ctx, "/applist", self.params(), MAX_ANSWER).await?;
        let doc = xml::parse(&body)?;
        let root = doc.root_element();
        let mut apps = vec![];
        for n in root.children().filter(|c| c.is_element() && c.tag_name().name() == "App") {
            apps.push((xml::child_int(n, "ID")?, xml::child_text(n, "AppTitle").unwrap_or_default()));
        }
        xml::check_status(root)?;
        Ok(apps.into_iter().map(|(id, t)| App { id, title: clip(&t, 200) }).filter(|a| !a.title.is_empty()).collect())
    }

    /// Fetches an app's box art. The bytes come from another computer, so they must look like a
    /// PNG or JPEG, and a caller stores and serves them as nothing else. Returns the bytes and
    /// the file extension (`.png` or `.jpg`).
    pub async fn app_image(&self, id: i64) -> Result<(Vec<u8>, &'static str)> {
        let ctx = Ctx::default().within(3 * QUESTION_TIMEOUT);
        let mut q = self.params();
        q.set("appid", id.to_string());
        q.set("AssetType", "2");
        q.set("AssetIdx", "0");
        let body = self.ask(&ctx, "/appasset", q, MAX_IMAGE).await?;
        if body.len() > 8 && body.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Ok((body, ".png"));
        }
        if body.len() > 3 && body.starts_with(&[0xff, 0xd8, 0xff]) {
            return Ok((body, ".jpg"));
        }
        Err(Error::BadAnswer)
    }

    /// Asks the PC to start an app and get ready to stream it.
    pub async fn launch(&self, o: &StreamOptions) -> Result<Launched> {
        self.start_stream("/launch", o).await
    }

    /// Asks the PC to stream what it's already running.
    pub async fn resume(&self, o: &StreamOptions) -> Result<Launched> {
        self.start_stream("/resume", o).await
    }

    async fn start_stream(&self, path: &str, o: &StreamOptions) -> Result<Launched> {
        // A game takes a while to start.
        let ctx = Ctx::default().within(LAUNCH_TIMEOUT);
        let body = self.ask(&ctx, path, o.query(self), MAX_ANSWER).await?;
        let doc = xml::parse(&body)?;
        let root = doc.root_element();
        let (code, message) = xml::status_parts(root);
        if code == 400 && message.contains("already running") {
            return Err(Error::Busy);
        }
        xml::check_status(root)?;
        // The address in it is the PC's own view of itself, so only its scheme and port matter to
        // the stream, and it's checked against the address already allowed.
        Ok(Launched { session_url: clip(&xml::child_text(root, "sessionUrl0").unwrap_or_default(), 200), key: o.key, iv: o.iv })
    }

    /// Starts an app for another client to pick up with `resume`. The stream keys sent here are
    /// thrown away, as nothing here will stream with them.
    pub async fn start_only(&self, app_id: i64) -> Result<()> {
        let o = StreamOptions { app_id, width: 1920, height: 1080, fps: 60, key: random(), iv: random(), local_audio: false };
        self.launch(&o).await.map(|_| ())
    }

    /// Ends whatever is running on the PC, and any stream of it. A PC answers once the game has
    /// gone, which can take a while, and it answers nothing else until then.
    pub async fn quit(&self) -> Result<()> {
        let ctx = Ctx::default().within(LAUNCH_TIMEOUT);
        let body = self.ask(&ctx, "/cancel", self.params(), MAX_ANSWER).await?;
        let doc = xml::parse(&body)?;
        xml::check_status(doc.root_element())
    }
}

/// What a PC says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    /// Its host name.
    pub name: String,
    /// The server's app version, such as `7.1.431.-1`.
    pub version: String,
    /// The version of the vendor server it imitates.
    #[serde(skip)]
    pub gfe_version: String,
    /// Which video codecs it supports, as a bit set.
    #[serde(skip)]
    pub codec_modes: i64,
    /// The PC's unique ID.
    pub uuid: String,
    /// Its MAC address, which only the encrypted port gives.
    #[serde(skip)]
    pub mac: String,
    /// The ID of the app running now, or 0.
    pub current_game: i64,
    /// `SUNSHINE_SERVER_FREE` or `SUNSHINE_SERVER_BUSY`.
    #[serde(skip)]
    pub state: String,
    /// Whether it says this client is paired.
    #[serde(skip)]
    pub paired: i64,
    /// The encrypted port it says it uses.
    #[serde(skip)]
    pub https_port: i64,
    /// The base port it says it uses.
    #[serde(skip)]
    pub external_port: i64,
}

impl Info {
    /// Whether something is running on the PC.
    pub fn busy(&self) -> bool {
        self.current_game != 0 || self.state.ends_with("_BUSY")
    }
}

pub(crate) fn parse_info(body: &[u8]) -> Result<Info> {
    let doc = xml::parse(body)?;
    let root = doc.root_element();
    let text = |n: &str| xml::child_text(root, n).unwrap_or_default();
    let info = Info {
        name: clip(&text("hostname"), 128),
        version: clip(&text("appversion"), 64),
        gfe_version: text("GfeVersion"),
        codec_modes: xml::child_int(root, "ServerCodecModeSupport")?,
        uuid: clip(&text("uniqueid"), 64),
        mac: text("mac"),
        current_game: xml::child_int(root, "currentgame")?,
        state: text("state"),
        paired: xml::child_int(root, "PairStatus")?,
        https_port: xml::child_int(root, "HttpsPort")?,
        external_port: xml::child_int(root, "ExternalPort")?,
    };
    xml::check_status(root)?;
    if text("uniqueid").is_empty() {
        return Err(Error::BadAnswer);
    }
    Ok(info)
}

/// One thing a PC offers to run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    /// Its ID on the PC.
    pub id: i64,
    /// Its title, clipped.
    pub title: String,
}

/// What a stream is asked for. `key` and `iv` protect the stream's input, and are made fresh for
/// each one by whoever is going to receive it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamOptions {
    /// The app to start (ignored by resume).
    pub app_id: i64,
    /// Video width.
    pub width: u32,
    /// Video height.
    pub height: u32,
    /// Frames per second.
    pub fps: u32,
    /// The stream's input key (`rikey`).
    pub key: [u8; 16],
    /// The stream's input IV (`riiv`); its first four bytes make the key's ID.
    pub iv: [u8; 16],
    /// Also play the sound on the PC itself.
    pub local_audio: bool,
}

impl StreamOptions {
    /// The key's ID is the IV's first four bytes, as a signed number.
    pub fn key_id(&self) -> i32 {
        i32::from_be_bytes([self.iv[0], self.iv[1], self.iv[2], self.iv[3]])
    }

    fn query(&self, c: &Client) -> Query {
        let mut q = c.params();
        if self.app_id > 0 {
            q.set("appid", self.app_id.to_string());
        }
        q.set("mode", format!("{}x{}x{}", self.width, self.height, self.fps));
        q.set("additionalStates", "1");
        q.set("sops", "0"); // the PC's display settings are left alone
        q.set("rikey", hex_encode(&self.key));
        q.set("rikeyid", self.key_id().to_string());
        q.set("localAudioPlayMode", if self.local_audio { "1" } else { "0" });
        q.set("surroundAudioInfo", "196610");
        q.set("remoteControllersBitmap", "15");
        q.set("gcmap", "15");
        q.set("gcpersist", "0");
        q.set("corever", "1");
        q
    }
}

/// What the PC says when a stream can begin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launched {
    /// The RTSP address the stream starts from.
    pub session_url: String,
    /// The stream's input key that was sent (`rikey`).
    pub key: [u8; 16],
    /// The stream's input IV that was sent (`riiv`).
    pub iv: [u8; 16],
}
