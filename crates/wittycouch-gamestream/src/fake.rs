// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A stand-in for the game-stream server, for tests. It speaks the same protocol from the
//! server's side, including the certificate checks and the long wait for a PIN, and it can be
//! told to misbehave. It is written from the protocol, not from any server's code. It serves on
//! 127.0.0.1 only.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use getrandom::SysRng;
use getrandom::rand_core::UnwrapErr;
use rsa::RsaPrivateKey;
use rsa::pkcs8::EncodePrivateKey;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, oneshot};
use tokio::task::JoinHandle;

use crate::identity::{cert_signature, make_cert, pem_decode, pem_encode, sign, verify_signed};
use crate::pair::aes_ecb;
use crate::util::{hex_decode, hex_encode, random};

/// One thing the fake offers.
#[derive(Debug, Clone)]
pub struct App {
    /// Its ID.
    pub id: i64,
    /// Its title.
    pub title: String,
    /// Its picture; `None` means the same default picture for all.
    pub image: Option<Vec<u8>>,
}

impl App {
    /// An app without a picture of its own.
    pub fn new(id: i64, title: &str) -> App {
        App { id, title: title.to_string(), image: None }
    }
}

/// What the fake says and how it misbehaves. Change it with [`Sunshine::settings`].
#[derive(Debug, Clone)]
pub struct Settings {
    /// Its host name.
    pub name: String,
    /// Its unique ID.
    pub uuid: String,
    /// Its MAC address.
    pub mac: String,
    /// Its app version.
    pub version: String,
    /// What it offers.
    pub apps: Vec<App>,
    /// Offers one certificate, signs with another: someone in the middle.
    pub wrong_cert_in_pairing: bool,
    /// Doesn't know the PIN.
    pub wrong_hash: bool,
    /// How long a PIN may take before 408.
    pub hold_pair_for: Duration,
    /// Answers something that isn't XML.
    pub garbage: bool,
    /// Answers something endless.
    pub huge: bool,
    /// Serves a picture that is far too big.
    pub huge_image: bool,
    /// Serves a picture that isn't one.
    pub not_image: bool,
    /// The web interface's user name.
    pub web_user: String,
    /// The web interface's password.
    pub web_pass: String,
    /// Asleep: connections are let in and dropped at once, as a PC that doesn't answer.
    pub asleep: bool,
}

struct Pairing {
    id: String,
    name: String,
    client_der: Vec<u8>,
    pin: Option<oneshot::Sender<String>>,
    key: Option<Vec<u8>>,
    challenge: Vec<u8>,
    secret: Vec<u8>,
    hash_seen: Vec<u8>,
    done: bool,
}

#[derive(Default)]
struct State {
    paired: Vec<Vec<u8>>,
    pending: HashMap<String, Pairing>,
    current: i64,
    launches: usize,
    cancels: usize,
    last_launch: String,
}

struct Shared {
    settings: Mutex<Settings>,
    state: Mutex<State>,
    base: u16,
    cert_der: Vec<u8>,
    cert_sig: Vec<u8>,
    key: Arc<RsaPrivateKey>,
    other: OnceLock<RsaPrivateKey>,
    waiting: Semaphore,
    assets: AtomicI64,
}

/// A running fake PC.
pub struct Sunshine {
    shared: Arc<Shared>,
    tasks: Vec<JoinHandle<()>>,
    cert_pem: Vec<u8>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The same server key for every fake in a process: making RSA keys is the slow part of a test.
fn server_key() -> Arc<RsaPrivateKey> {
    static K: OnceLock<Arc<RsaPrivateKey>> = OnceLock::new();
    K.get_or_init(|| Arc::new(RsaPrivateKey::new(&mut UnwrapErr(SysRng), 2048).expect("a key"))).clone()
}

impl Sunshine {
    /// Runs a fake on three free ports in the server's arrangement (base-5, base, base+1).
    pub async fn start() -> io::Result<Sunshine> {
        let key = server_key();
        let cert_der = make_cert(&key, "Sunshine Gamestream Host", 365, false, true).map_err(io::Error::other)?;
        // Three ports close together, away from the range the system hands out by itself:
        // Windows gives out neighbouring ports, which are often still closing.
        let mut found = None;
        for _ in 0..200 {
            let base = 20000 + (u32::from_le_bytes(random::<4>()) % 20000) as u16;
            let (a, b, c) = (
                TcpListener::bind(("127.0.0.1", base - 5)).await,
                TcpListener::bind(("127.0.0.1", base)).await,
                TcpListener::bind(("127.0.0.1", base + 1)).await,
            );
            if let (Ok(a), Ok(b), Ok(c)) = (a, b, c) {
                found = Some((base, a, b, c));
                break;
            }
        }
        let Some((base, https, http, web)) = found else { return Err(io::Error::other("no free ports")) };
        let settings = Settings {
            name: "Test Rig".into(),
            uuid: "11111111-2222-3333-4444-555555555555".into(),
            mac: "aa:bb:cc:dd:ee:02".into(),
            version: "7.1.431.-1".into(),
            apps: vec![
                App::new(881448767, "Desktop"),
                App::new(1093255277, "Steam Big Picture"),
                App { id: 7, title: "Space Game".into(), image: Some(tiny_png(1)) },
            ],
            wrong_cert_in_pairing: false,
            wrong_hash: false,
            hold_pair_for: Duration::from_secs(60),
            garbage: false,
            huge: false,
            huge_image: false,
            not_image: false,
            web_user: "admin".into(),
            web_pass: "secret".into(),
            asleep: false,
        };
        let shared = Arc::new(Shared {
            settings: Mutex::new(settings),
            state: Mutex::new(State::default()),
            base,
            cert_sig: cert_signature(&cert_der).ok_or_else(|| io::Error::other("bad cert"))?,
            cert_der,
            key,
            other: OnceLock::new(),
            waiting: Semaphore::new(0),
            assets: AtomicI64::new(0),
        });
        let tls = Arc::new(tls_config(&shared));
        let cert_pem = pem_encode("CERTIFICATE", &shared.cert_der);
        let tasks = vec![
            tokio::spawn(accept(http, shared.clone(), None, Kind::Plain)),
            tokio::spawn(accept(https, shared.clone(), Some(tls.clone()), Kind::Secure)),
            tokio::spawn(accept(web, shared.clone(), Some(tls), Kind::Web)),
        ];
        Ok(Sunshine { shared, tasks, cert_pem })
    }

    /// The base port, as a client wants it.
    pub fn port(&self) -> u16 {
        self.shared.base
    }
    /// The certificate it serves, in PEM form.
    pub fn cert_pem(&self) -> &[u8] {
        &self.cert_pem
    }
    /// Its settings, to change what it says or how it misbehaves.
    pub fn settings(&self) -> MutexGuard<'_, Settings> {
        lock(&self.shared.settings)
    }

    /// Stops it and waits until its ports are closed. Connections waiting on a PIN are dropped.
    pub async fn close(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
        for t in self.tasks.drain(..) {
            let _ = t.await;
        }
    }

    /// Blocks until something has started to pair, or times out.
    pub async fn wait_for_pairing(&self, d: Duration) -> bool {
        match tokio::time::timeout(d, self.shared.waiting.acquire()).await {
            Ok(Ok(p)) => {
                p.forget();
                true
            }
            _ => false,
        }
    }

    /// Someone typing a PIN into the web interface, for whatever is waiting.
    pub fn type_pin(&self, pin: &str) -> bool {
        let mut st = lock(&self.shared.state);
        for p in st.pending.values_mut() {
            if !p.done
                && let Some(tx) = p.pin.take()
            {
                p.done = true;
                let _ = tx.send(pin.to_string());
                return true;
            }
        }
        false
    }

    /// Whether a certificate in PEM form has paired.
    pub fn is_paired(&self, cert_pem: &[u8]) -> bool {
        pem_decode(cert_pem).is_some_and(|d| lock(&self.shared.state).paired.contains(&d))
    }

    /// Someone removing every client from the PC's list.
    pub fn forget(&self) {
        lock(&self.shared.state).paired.clear();
    }

    /// What's running now (0 for nothing).
    pub fn running(&self) -> i64 {
        lock(&self.shared.state).current
    }

    /// Pretends something else started a game.
    pub fn set_running(&self, id: i64) {
        lock(&self.shared.state).current = id;
    }

    /// How many launches and cancels it has seen.
    pub fn counts(&self) -> (usize, usize) {
        let st = lock(&self.shared.state);
        (st.launches, st.cancels)
    }

    /// Pretends another device is waiting to pair, for the web interface's list.
    pub fn pending_device(&self, name: &str) {
        lock(&self.shared.state).pending.insert(
            format!("device-{name}"),
            Pairing {
                id: "a".repeat(32),
                name: name.to_string(),
                client_der: vec![],
                pin: None,
                key: None,
                challenge: vec![],
                secret: vec![],
                hash_seen: vec![],
                done: false,
            },
        );
    }

    /// How many game pictures have been asked for.
    pub fn assets(&self) -> i64 {
        self.shared.assets.load(Ordering::SeqCst)
    }

    /// The query of the last launch or resume it saw.
    pub fn last_launch(&self) -> String {
        lock(&self.shared.state).last_launch.clone()
    }
}

impl Drop for Sunshine {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    Secure,
    Web,
}

/// Takes any client certificate, or none: the handlers decide who is paired.
#[derive(Debug)]
struct AnyClient(Vec<SignatureScheme>);

impl ClientCertVerifier for AnyClient {
    fn offer_client_auth(&self) -> bool {
        true
    }
    fn client_auth_mandatory(&self) -> bool {
        false
    }
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: rustls::pki_types::UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &crate::http::provider().signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &crate::http::provider().signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.clone()
    }
}

fn tls_config(sh: &Shared) -> rustls::ServerConfig {
    let provider = crate::http::provider();
    let schemes = provider.signature_verification_algorithms.supported_schemes();
    let pk8 = sh.key.to_pkcs8_der().expect("key");
    rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_client_cert_verifier(Arc::new(AnyClient(schemes)))
        .with_single_cert(vec![CertificateDer::from(sh.cert_der.clone())], PrivatePkcs8KeyDer::from(pk8.as_bytes().to_vec()).into())
        .expect("cert")
}

async fn accept(l: TcpListener, sh: Arc<Shared>, tls: Option<Arc<rustls::ServerConfig>>, kind: Kind) {
    loop {
        let Ok((s, _)) = l.accept().await else { return };
        if lock(&sh.settings).asleep {
            continue;
        }
        let (sh, tls) = (sh.clone(), tls.clone());
        tokio::spawn(async move {
            match tls {
                None => serve(s, sh, kind, vec![]).await,
                Some(cfg) => {
                    let Ok(t) = tokio_rustls::TlsAcceptor::from(cfg).accept(s).await else { return };
                    let peer = t.get_ref().1.peer_certificates().and_then(|c| c.first()).map(|c| c.as_ref().to_vec()).unwrap_or_default();
                    serve_tls(t, sh, kind, peer).await;
                }
            }
        });
    }
}

struct Req {
    method: String,
    path: String,
    query: HashMap<String, String>,
    raw_query: String,
    auth: Option<(String, String)>,
    body: Vec<u8>,
}

enum Reply {
    Xml(String),
    Json(u16, String),
    Status(u16),
    Raw(Vec<u8>, &'static str),
    /// An answer with no length, ended by closing: `n` zero bytes.
    Endless(usize),
    Nothing,
}

async fn read_req<S: AsyncReadExt + Unpin>(s: &mut S) -> Option<Req> {
    let mut buf = vec![];
    let mut chunk = vec![0u8; 4096];
    let (head_len, method, target, auth, length) = loop {
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut r = httparse::Request::new(&mut headers);
        match r.parse(&buf).ok()? {
            httparse::Status::Complete(n) => {
                let mut auth = None;
                let mut length = 0usize;
                for h in r.headers.iter() {
                    if h.name.eq_ignore_ascii_case("authorization") {
                        let v = String::from_utf8_lossy(h.value).to_string();
                        if let Some(b) = v.strip_prefix("Basic ") {
                            auth = Some(b.to_string());
                        }
                    } else if h.name.eq_ignore_ascii_case("content-length") {
                        length = String::from_utf8_lossy(h.value).trim().parse().ok()?;
                    }
                }
                break (n, r.method?.to_string(), r.path?.to_string(), auth, length);
            }
            httparse::Status::Partial => {
                let n = s.read(&mut chunk).await.ok()?;
                if n == 0 || buf.len() > 1 << 20 {
                    return None;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
        }
    };
    while buf.len() < head_len + length {
        let n = s.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let (path, raw_query) = target.split_once('?').map_or((target.clone(), String::new()), |(p, q)| (p.to_string(), q.to_string()));
    let query = raw_query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| p.split_once('=').unwrap_or((p, "")))
        .map(|(k, v)| (unescape(k), unescape(v)))
        .collect();
    let auth = auth.and_then(|b| {
        let dec = decode_base64(&b)?;
        let s = String::from_utf8(dec).ok()?;
        s.split_once(':').map(|(u, p)| (u.to_string(), p.to_string()))
    });
    Some(Req { method, path, query, raw_query, auth, body: buf[head_len..head_len + length].to_vec() })
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() && hex_decode(&s[i + 1..i + 3]).is_some() => {
                out.push(hex_decode(&s[i + 1..i + 3]).unwrap_or_default()[0]);
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn decode_base64(s: &str) -> Option<Vec<u8>> {
    let mut out = vec![];
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = acc << 6 | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

async fn write_reply<S: AsyncWriteExt + Unpin>(s: &mut S, r: Reply) {
    let (code, ctype, body): (u16, &str, Vec<u8>) = match r {
        Reply::Xml(x) => (200, "text/xml", x.into_bytes()),
        Reply::Json(c, j) => (c, "application/json", j.into_bytes()),
        Reply::Status(c) => (c, "text/plain", vec![]),
        Reply::Raw(b, t) => (200, t, b),
        Reply::Nothing => return,
        Reply::Endless(n) => {
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/xml\r\n\r\n").await;
            let zeros = vec![0u8; 1024];
            for _ in 0..n.div_ceil(1024) {
                if s.write_all(&zeros).await.is_err() {
                    return;
                }
            }
            let _ = s.shutdown().await;
            return;
        }
    };
    let head = format!("HTTP/1.1 {code} X\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    let _ = s.write_all(head.as_bytes()).await;
    let _ = s.write_all(&body).await;
    let _ = s.shutdown().await;
}

async fn serve(mut s: TcpStream, sh: Arc<Shared>, kind: Kind, peer: Vec<u8>) {
    let Some(req) = read_req(&mut s).await else { return };
    let reply = if kind == Kind::Plain && req.path == "/pair" && req.method == "GET" {
        pair(&sh, &req, &mut s).await
    } else {
        handle(&sh, kind, &req, &peer)
    };
    write_reply(&mut s, reply).await;
}

async fn serve_tls(mut s: tokio_rustls::server::TlsStream<TcpStream>, sh: Arc<Shared>, kind: Kind, peer: Vec<u8>) {
    let Some(req) = read_req(&mut s).await else { return };
    let reply = handle(&sh, kind, &req, &peer);
    write_reply(&mut s, reply).await;
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn handle(sh: &Shared, kind: Kind, req: &Req, peer: &[u8]) -> Reply {
    match (kind, req.method.as_str(), req.path.as_str()) {
        (Kind::Plain, "GET", "/serverinfo") => info(sh, false),
        (Kind::Web, _, "/api/pin") => web_pin(sh, req),
        (Kind::Secure, "GET", p) => {
            if !lock(&sh.state).paired.iter().any(|c| c.as_slice() == peer) || peer.is_empty() {
                return Reply::Xml(
                    r#"<root status_code="401" status_message="The client is not authorized. Certificate verification failed."/>"#.into(),
                );
            }
            match p {
                "/serverinfo" => info(sh, true),
                "/applist" => apps(sh),
                "/appasset" => asset(sh, req),
                "/launch" => launch(sh, req),
                "/resume" => resume(sh, req),
                "/cancel" => {
                    let mut st = lock(&sh.state);
                    st.current = 0;
                    st.cancels += 1;
                    Reply::Xml(r#"<root status_code="200"><cancel>1</cancel></root>"#.into())
                }
                "/pair" => Reply::Xml(r#"<root status_code="200"><paired>1</paired></root>"#.into()),
                _ => Reply::Status(404),
            }
        }
        _ => Reply::Status(404),
    }
}

fn info(sh: &Shared, secure: bool) -> Reply {
    let s = lock(&sh.settings).clone();
    if s.garbage {
        return Reply::Xml("<html>this is a printer</html>".into());
    }
    if s.huge {
        return Reply::Endless(6000 * 1024);
    }
    let cur = lock(&sh.state).current;
    let (mac, status) = if secure { (s.mac.as_str(), 1) } else { ("00:00:00:00:00:00", 0) };
    let state = if cur > 0 { "SUNSHINE_SERVER_BUSY" } else { "SUNSHINE_SERVER_FREE" };
    Reply::Xml(format!(
        r#"<?xml version="1.0" encoding="utf-8"?><root status_code="200"><hostname>{}</hostname><appversion>{}</appversion><GfeVersion>3.23.0.74</GfeVersion><uniqueid>{}</uniqueid><HttpsPort>{}</HttpsPort><ExternalPort>{}</ExternalPort><mac>{}</mac><LocalIP>127.0.0.1</LocalIP><ServerCodecModeSupport>1</ServerCodecModeSupport><PairStatus>{}</PairStatus><currentgame>{}</currentgame><state>{}</state></root>"#,
        esc(&s.name),
        s.version,
        s.uuid,
        sh.base - 5,
        sh.base,
        mac,
        status,
        cur,
        state
    ))
}

fn apps(sh: &Shared) -> Reply {
    let mut b = String::from(r#"<?xml version="1.0" encoding="utf-8"?><root status_code="200">"#);
    for a in &lock(&sh.settings).apps {
        b.push_str(&format!("<App><IsHdrSupported>0</IsHdrSupported><AppTitle>{}</AppTitle><ID>{}</ID></App>", esc(&a.title), a.id));
    }
    b.push_str("</root>");
    Reply::Xml(b)
}

fn asset(sh: &Shared, req: &Req) -> Reply {
    sh.assets.fetch_add(1, Ordering::SeqCst);
    let id: i64 = req.query.get("appid").and_then(|v| v.parse().ok()).unwrap_or(0);
    let s = lock(&sh.settings);
    if s.huge_image {
        let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
        b.extend(vec![0u8; 9 << 20]);
        return Reply::Raw(b, "image/png");
    }
    if s.not_image {
        return Reply::Raw(b"<svg onload=alert(1)>".to_vec(), "image/png");
    }
    let img = s.apps.iter().find(|a| a.id == id).and_then(|a| a.image.clone()).unwrap_or_else(|| tiny_png(0));
    Reply::Raw(img, "image/png")
}

fn resume(sh: &Shared, req: &Req) -> Reply {
    let mut st = lock(&sh.state);
    st.last_launch = req.raw_query.clone();
    if st.current == 0 {
        return Reply::Xml(r#"<root status_code="503" status_message="No running app to resume"><resume>0</resume></root>"#.into());
    }
    Reply::Xml(format!(
        r#"<root status_code="200"><sessionUrl0>rtsp://127.0.0.1:{}</sessionUrl0><resume>1</resume></root>"#,
        u32::from(sh.base) + 21
    ))
}

fn launch(sh: &Shared, req: &Req) -> Reply {
    lock(&sh.state).last_launch = req.raw_query.clone();
    for need in ["rikey", "rikeyid", "localAudioPlayMode", "appid"] {
        if req.query.get(need).is_none_or(String::is_empty) {
            return Reply::Xml(
                r#"<root status_code="400" status_message="Missing a required launch parameter"><resume>0</resume></root>"#.into(),
            );
        }
    }
    let id: i64 = req.query.get("appid").and_then(|v| v.parse().ok()).unwrap_or(0);
    let found = lock(&sh.settings).apps.iter().any(|a| a.id == id);
    let mut st = lock(&sh.state);
    if st.current > 0 {
        return Reply::Xml(
            r#"<root status_code="400" status_message="An app is already running on this host"><resume>0</resume></root>"#.into(),
        );
    }
    if !found {
        return Reply::Xml(
            r#"<root status_code="404" status_message="Cannot find requested application"><gamesession>0</gamesession></root>"#.into(),
        );
    }
    st.current = id;
    st.launches += 1;
    Reply::Xml(format!(
        r#"<root status_code="200"><sessionUrl0>rtsp://127.0.0.1:{}</sessionUrl0><gamesession>1</gamesession></root>"#,
        u32::from(sh.base) + 21
    ))
}

fn web_pin(sh: &Shared, req: &Req) -> Reply {
    let (user, pass) = {
        let s = lock(&sh.settings);
        (s.web_user.clone(), s.web_pass.clone())
    };
    if req.auth.as_ref() != Some(&(user, pass)) {
        return Reply::Status(401);
    }
    match req.method.as_str() {
        "GET" => {
            let st = lock(&sh.state);
            let list: Vec<_> = st.pending.values().filter(|p| !p.done).map(|p| serde_json::json!({"id": p.id, "name": p.name})).collect();
            Reply::Json(200, serde_json::json!({"pairings": list}).to_string())
        }
        "POST" => {
            let Ok(b) = serde_json::from_slice::<serde_json::Value>(&req.body) else { return Reply::Status(400) };
            let id = b["pairing_id"].as_str().unwrap_or("");
            let pin = b["pin"].as_str().unwrap_or("");
            let mut status = false;
            let mut st = lock(&sh.state);
            let key = st.pending.iter().find(|(_, p)| p.id == id && !p.done).map(|(k, _)| k.clone());
            if let Some(k) = key {
                status = pin == "4321"; // the fake's device always shows this PIN
                st.pending.remove(&k);
            }
            Reply::Json(200, serde_json::json!({"status": status}).to_string())
        }
        _ => Reply::Status(405),
    }
}

fn pair_fail(code: u16, msg: &str) -> Reply {
    Reply::Xml(format!(r#"<root status_code="{code}" status_message="{}"><paired>0</paired></root>"#, esc(msg)))
}

async fn pair(sh: &Shared, req: &Req, conn: &mut TcpStream) -> Reply {
    let q = &req.query;
    let id = q.get("uniqueid").cloned().unwrap_or_default();
    let get = |k: &str| q.get(k).cloned().unwrap_or_default();
    if q.get("phrase").is_some_and(|p| p == "getservercert") {
        let Some(cert_pem) = hex_decode(&get("clientcert")) else { return pair_fail(400, "bad certificate") };
        let Some(der) = pem_decode(&cert_pem) else { return pair_fail(400, "bad certificate") };
        if x509_cert::Certificate::from_der_ok(&der).is_none() {
            return pair_fail(400, "bad certificate");
        }
        let salt = match hex_decode(&get("salt")) {
            Some(s) if s.len() == 16 => s,
            _ => return pair_fail(400, "Salt too short"),
        };
        let (tx, rx) = oneshot::channel();
        {
            let mut st = lock(&sh.state);
            if st.pending.get(&id).is_some_and(|old| old.key.is_none() && !old.done) {
                return pair_fail(409, "A pairing session with this uniqueid already exists");
            }
            st.pending.insert(
                id.clone(),
                Pairing {
                    id: "b".repeat(32),
                    name: get("devicename"),
                    client_der: der,
                    pin: Some(tx),
                    key: None,
                    challenge: vec![],
                    secret: vec![],
                    hash_seen: vec![],
                    done: false,
                },
            );
        }
        sh.waiting.add_permits(1);
        let hold = lock(&sh.settings).hold_pair_for;
        let mut probe = [0u8; 1];
        let pin = tokio::select! {
            r = rx => match r { Ok(p) => p, Err(_) => return Reply::Nothing },
            () = tokio::time::sleep(hold) => return pair_fail(408, "Pairing session expired"),
            // The client gave up: it closed the connection while waiting.
            _ = conn.read(&mut probe) => return Reply::Nothing,
        };
        let mut data = salt;
        data.extend_from_slice(pin.as_bytes());
        let key = sha2_16(&data);
        if let Some(p) = lock(&sh.state).pending.get_mut(&id) {
            p.key = Some(key);
        }
        let pem = pem_encode("CERTIFICATE", &sh.cert_der);
        return Reply::Xml(format!(r#"<root status_code="200"><paired>1</paired><plaincert>{}</plaincert></root>"#, hex_encode(&pem)));
    }
    let mut st = lock(&sh.state);
    let Some(p) = st.pending.get_mut(&id) else { return pair_fail(400, "Invalid uniqueid") };
    let Some(key) = p.key.clone() else { return pair_fail(400, "Invalid uniqueid") };
    let settings = lock(&sh.settings).clone();
    if !get("clientchallenge").is_empty() {
        let Some(enc) = hex_decode(&get("clientchallenge")) else { return pair_fail(400, "bad challenge") };
        let Ok(challenge) = aes_ecb(&key, &enc[..enc.len() / 16 * 16], false) else { return pair_fail(400, "bad challenge") };
        p.secret = random::<16>().to_vec();
        let mut sum = sha256_of(&[&challenge, &sh.cert_sig, &p.secret]);
        if settings.wrong_hash {
            sum[0] ^= 0xff;
        }
        p.challenge = random::<16>().to_vec();
        sum.extend_from_slice(&p.challenge);
        let out = aes_ecb(&key, &sum, true).unwrap_or_default();
        return Reply::Xml(format!(
            r#"<root status_code="200"><paired>1</paired><challengeresponse>{}</challengeresponse></root>"#,
            hex_encode(&out)
        ));
    }
    if !get("serverchallengeresp").is_empty() {
        let Some(enc) = hex_decode(&get("serverchallengeresp")) else { return pair_fail(400, "bad response") };
        p.hash_seen = aes_ecb(&key, &enc[..enc.len() / 16 * 16], false).unwrap_or_default();
        let sig = if settings.wrong_cert_in_pairing {
            let other = sh.other.get_or_init(|| RsaPrivateKey::new(&mut UnwrapErr(SysRng), 2048).expect("a key"));
            sign(other, &p.secret)
        } else {
            sign(&sh.key, &p.secret)
        };
        let mut both = p.secret.clone();
        both.extend_from_slice(&sig);
        return Reply::Xml(format!(
            r#"<root status_code="200"><paired>1</paired><pairingsecret>{}</pairingsecret></root>"#,
            hex_encode(&both)
        ));
    }
    if !get("clientpairingsecret").is_empty() {
        let raw = match hex_decode(&get("clientpairingsecret")) {
            Some(r) if r.len() > 16 => r,
            _ => return pair_fail(400, "bad secret"),
        };
        let (secret, sig) = raw.split_at(16);
        let client_sig = cert_signature(&p.client_der).unwrap_or_default();
        let good = sha256_of(&[&p.challenge, &client_sig, secret]) == p.hash_seen && verify_signed(&p.client_der, secret, sig);
        let der = p.client_der.clone();
        st.pending.remove(&id);
        if good {
            st.paired.push(der);
        }
        return Reply::Xml(format!(r#"<root status_code="200"><paired>{}</paired></root>"#, u8::from(good)));
    }
    pair_fail(400, "Invalid pairing request")
}

fn sha256_of(parts: &[&[u8]]) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().to_vec()
}

fn sha2_16(data: &[u8]) -> Vec<u8> {
    sha256_of(&[data])[..16].to_vec()
}

/// A small picture whose bytes differ by `n`.
fn tiny_png(n: u8) -> Vec<u8> {
    let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
    v.extend_from_slice(&[n, b'p', b'n', b'g']);
    v
}

trait FromDerOk: Sized {
    fn from_der_ok(der: &[u8]) -> Option<Self>;
}
impl FromDerOk for x509_cert::Certificate {
    fn from_der_ok(der: &[u8]) -> Option<Self> {
        use x509_cert::der::Decode;
        Self::from_der(der).ok()
    }
}
