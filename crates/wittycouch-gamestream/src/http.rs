// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The smallest HTTP/1.1 client these questions need: one GET (or POST) per connection, plain or
//! over TLS to a pinned self-signed certificate, with the address policy checked while connecting.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{WebPkiSupportedAlgorithms, ring as ring_provider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::address::Policy;
use crate::error::{Error, Result};
use crate::identity::Identity;
use crate::util::Query;

/// How long connecting, and the TLS handshake, may take. A PC that doesn't answer is usually asleep.
pub(crate) const QUESTION_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_HEAD: usize = 64 * 1024;

pub(crate) struct Target<'a> {
    pub host: &'a str,
    pub port: u16,
    pub policy: Policy,
}

pub(crate) enum Security<'a> {
    Plain,
    /// TLS to exactly this certificate (DER), with a client certificate if an identity is given.
    Pinned {
        cert_der: &'a [u8],
        identity: Option<&'a Identity>,
    },
}

pub(crate) struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: Query,
    pub headers: Vec<(&'a str, String)>,
    pub body: Option<Vec<u8>>,
    /// Over the limit is an error, and a redirect is refused. Off for the web interface, which
    /// answers by status.
    pub strict: bool,
}

impl<'a> Request<'a> {
    pub fn get(path: &'a str, query: Query) -> Self {
        Request { method: "GET", path, query, headers: vec![], body: None, strict: true }
    }
}

pub(crate) struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Connects, applying the policy to each address before anything is sent. The check is made on
/// literal addresses first, then on every address a name resolves to.
async fn connect(t: &Target<'_>) -> Result<TcpStream> {
    let addrs: Vec<SocketAddr> = if let Ok(ip) = t.host.parse::<IpAddr>() {
        t.policy.allow(ip)?;
        vec![SocketAddr::new(ip, t.port)]
    } else {
        let found = timeout(QUESTION_TIMEOUT, tokio::net::lookup_host((t.host, t.port)))
            .await
            .map_err(|_| Error::NoAnswer)?
            .map_err(|_| Error::NoAnswer)?;
        let mut ok = vec![];
        let mut first_err = None;
        for a in found {
            match t.policy.allow(a.ip()) {
                Ok(()) => ok.push(a),
                Err(e) => {
                    first_err.get_or_insert(e);
                }
            }
        }
        if ok.is_empty() {
            return Err(first_err.unwrap_or(Error::NoAnswer));
        }
        ok
    };
    let attempt = async {
        let mut last = Error::NoAnswer;
        for a in addrs {
            match TcpStream::connect(a).await {
                Ok(s) => return Ok(s),
                Err(e) => last = explain_io(&e),
            }
        }
        Err(last)
    };
    let s = timeout(QUESTION_TIMEOUT, attempt).await.map_err(|_| Error::NoAnswer)??;
    let _ = s.set_nodelay(true);
    Ok(s)
}

/// Turns a failed connection into a reason someone can act on.
fn explain_io(e: &io::Error) -> Error {
    match e.kind() {
        io::ErrorKind::ConnectionRefused => Error::Refused,
        io::ErrorKind::InvalidData => Error::BadAnswer,
        _ if e.to_string().contains("refused") => Error::Refused, // Windows words this its own way
        _ => Error::NoAnswer,
    }
}

#[derive(Debug)]
struct Pin {
    der: Vec<u8>,
    mismatch: Arc<AtomicBool>,
    algs: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        end: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        if bool::from(end.as_ref().ct_eq(&self.der)) {
            Ok(ServerCertVerified::assertion())
        } else {
            self.mismatch.store(true, Ordering::SeqCst);
            Err(rustls::Error::General("certificate is not the pinned one".into()))
        }
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(m, c, d, &self.algs)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(m, c, d, &self.algs)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

/// The server's certificate is self-signed, so the usual checks don't apply: the exact match
/// replaces them.
fn tls_config(cert_der: &[u8], identity: Option<&Identity>, mismatch: Arc<AtomicBool>) -> Result<ClientConfig> {
    let provider = provider();
    let verifier = Pin { der: cert_der.to_vec(), mismatch, algs: provider.signature_verification_algorithms };
    let b = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(rustls::ALL_VERSIONS)
        .map_err(|_| Error::BadAnswer)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier));
    Ok(match identity {
        Some(i) => b
            .with_client_auth_cert(vec![CertificateDer::from(i.cert_der.clone())], PrivatePkcs8KeyDer::from(i.key_der.clone()).into())
            .map_err(|_| Error::NotPaired)?,
        None => b.with_no_client_auth(),
    })
}

/// The crypto the TLS here uses: the ring provider, which is the smaller of the two.
#[allow(deprecated)] // the replacement adds post-quantum key exchange, which a LAN PC can't use
pub(crate) fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(ring_provider::default_provider())
}

fn host_header(host: &str, port: u16) -> String {
    if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// Makes one request and reads the whole answer, up to `limit` bytes of body.
pub(crate) async fn send(t: &Target<'_>, sec: Security<'_>, req: Request<'_>, limit: usize) -> Result<Response> {
    let tcp = connect(t).await?;
    let mut head = format!("{} {}", req.method, req.path);
    let q = req.query.encode();
    if !q.is_empty() {
        head.push('?');
        head.push_str(&q);
    }
    head.push_str(&format!(" HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nUser-Agent: WittyCouch\r\n", host_header(t.host, t.port)));
    for (k, v) in &req.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some(b) = &req.body {
        head.push_str(&format!("Content-Length: {}\r\n", b.len()));
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    if let Some(b) = &req.body {
        out.extend_from_slice(b);
    }
    match sec {
        Security::Plain => exchange(tcp, &out, limit, &req).await,
        Security::Pinned { cert_der, identity } => {
            let mismatch = Arc::new(AtomicBool::new(false));
            let cfg = tls_config(cert_der, identity, mismatch.clone())?;
            let name = ServerName::try_from(t.host.to_string()).unwrap_or_else(|_| ServerName::try_from("localhost").expect("valid name"));
            let connector = tokio_rustls::TlsConnector::from(Arc::new(cfg));
            let tls = match timeout(QUESTION_TIMEOUT, connector.connect(name, tcp)).await {
                Err(_) => return Err(Error::NoAnswer),
                Ok(Ok(s)) => s,
                Ok(Err(e)) => return Err(tls_error(&e, &mismatch)),
            };
            exchange(tls, &out, limit, &req).await.map_err(|e| if mismatch.load(Ordering::SeqCst) { Error::CertChanged } else { e })
        }
    }
}

fn tls_error(e: &io::Error, mismatch: &AtomicBool) -> Error {
    if mismatch.load(Ordering::SeqCst) {
        return Error::CertChanged;
    }
    match e.kind() {
        io::ErrorKind::InvalidData => Error::BadAnswer,
        _ => explain_io(e),
    }
}

async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(mut s: S, out: &[u8], limit: usize, req: &Request<'_>) -> Result<Response> {
    s.write_all(out).await.map_err(|e| explain_io(&e))?;
    s.flush().await.map_err(|e| explain_io(&e))?;
    read_response(&mut s, limit, req.strict).await
}

struct Reader<S> {
    s: S,
    buf: Vec<u8>,
    eof: bool,
}

impl<S: AsyncRead + Unpin> Reader<S> {
    /// Reads more. Returns how many bytes came; 0 once the connection has ended.
    async fn fill(&mut self) -> Result<usize> {
        if self.eof {
            return Ok(0);
        }
        let mut chunk = vec![0u8; 16 * 1024]; // on the heap: a big array would swell every future above it
        match self.s.read(&mut chunk).await {
            Ok(0) => {
                self.eof = true;
                Ok(0)
            }
            Ok(n) => {
                self.buf.extend_from_slice(&chunk[..n]);
                Ok(n)
            }
            // A TLS peer that closes without saying so is the same as one that closes.
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                self.eof = true;
                Ok(0)
            }
            Err(e) => Err(explain_io(&e)),
        }
    }

    async fn line(&mut self, from: usize) -> Result<usize> {
        loop {
            if let Some(i) = self.buf[from..].windows(2).position(|w| w == b"\r\n") {
                return Ok(from + i);
            }
            if self.buf.len() - from > 1024 || self.fill().await? == 0 {
                return Err(Error::BadAnswer);
            }
        }
    }
}

async fn read_response<S: AsyncRead + Unpin>(s: &mut S, limit: usize, strict: bool) -> Result<Response> {
    let mut r = Reader { s, buf: vec![], eof: false };
    let (status, head_len, length, chunked) = loop {
        let mut headers = [httparse::EMPTY_HEADER; 64];
        let mut resp = httparse::Response::new(&mut headers);
        match resp.parse(&r.buf) {
            Ok(httparse::Status::Complete(n)) => {
                let mut length = None;
                let mut chunked = false;
                for h in resp.headers.iter() {
                    if h.name.eq_ignore_ascii_case("content-length") {
                        length = std::str::from_utf8(h.value).ok().and_then(|v| v.trim().parse::<usize>().ok());
                        if length.is_none() {
                            return Err(Error::BadAnswer);
                        }
                    } else if h.name.eq_ignore_ascii_case("transfer-encoding") {
                        chunked = String::from_utf8_lossy(h.value).to_ascii_lowercase().contains("chunked");
                    }
                }
                break (resp.code.unwrap_or(0), n, length, chunked);
            }
            Ok(httparse::Status::Partial) => {
                if r.buf.len() > MAX_HEAD {
                    return Err(Error::BadAnswer);
                }
                if r.fill().await? == 0 {
                    return Err(if r.buf.is_empty() { Error::NoAnswer } else { Error::BadAnswer });
                }
            }
            Err(_) => return Err(Error::BadAnswer),
        }
    };
    if strict && (300..400).contains(&status) {
        return Err(Error::BadAnswer);
    }
    r.buf.drain(..head_len);
    let too_big = || if strict { Err(Error::BadAnswer) } else { Ok(()) };
    let mut body: Vec<u8> = vec![];
    if chunked {
        loop {
            let end = r.line(0).await?;
            let size_text = std::str::from_utf8(&r.buf[..end]).map_err(|_| Error::BadAnswer)?;
            let size = usize::from_str_radix(size_text.split(';').next().unwrap_or("").trim(), 16).map_err(|_| Error::BadAnswer)?;
            r.buf.drain(..end + 2);
            if size == 0 {
                break;
            }
            if body.len().saturating_add(size) > limit {
                too_big()?;
                let room = limit - body.len();
                while r.buf.len() < room && r.fill().await? > 0 {}
                body.extend_from_slice(&r.buf[..r.buf.len().min(room)]);
                break;
            }
            while r.buf.len() < size + 2 {
                if r.fill().await? == 0 {
                    return Err(Error::NoAnswer);
                }
            }
            body.extend_from_slice(&r.buf[..size]);
            r.buf.drain(..size + 2);
        }
    } else if let Some(n) = length {
        let want = if n > limit {
            too_big()?;
            limit
        } else {
            n
        };
        while r.buf.len() < want {
            if r.fill().await? == 0 {
                return Err(Error::NoAnswer);
            }
        }
        body.extend_from_slice(&r.buf[..want]);
    } else {
        while r.buf.len() <= limit && r.fill().await? > 0 {}
        if r.buf.len() > limit {
            too_big()?;
        }
        body.extend_from_slice(&r.buf[..r.buf.len().min(limit)]);
    }
    Ok(Response { status, body })
}

#[cfg(feature = "fake")]
#[derive(Debug)]
struct Capture {
    slot: Arc<std::sync::Mutex<Vec<u8>>>,
    algs: WebPkiSupportedAlgorithms,
}

#[cfg(feature = "fake")]
impl ServerCertVerifier for Capture {
    fn verify_server_cert(
        &self,
        end: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        *self.slot.lock().unwrap_or_else(|e| e.into_inner()) = end.as_ref().to_vec();
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(m, c, d, &self.algs)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(m, c, d, &self.algs)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

/// Connects, takes whatever certificate the PC shows and hangs up. For tests against a PC they
/// own and have not paired with yet; nothing is sent.
#[cfg(feature = "fake")]
pub(crate) async fn peek_cert(t: &Target<'_>) -> Result<Vec<u8>> {
    let tcp = connect(t).await?;
    let provider = provider();
    let slot = Arc::new(std::sync::Mutex::new(vec![]));
    let cfg = ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(rustls::ALL_VERSIONS)
        .map_err(|_| Error::BadAnswer)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Capture { slot: slot.clone(), algs: provider.signature_verification_algorithms }))
        .with_no_client_auth();
    let name = ServerName::try_from(t.host.to_string()).unwrap_or_else(|_| ServerName::try_from("localhost").expect("valid name"));
    let _ = timeout(QUESTION_TIMEOUT, tokio_rustls::TlsConnector::from(Arc::new(cfg)).connect(name, tcp)).await;
    let der = slot.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if der.is_empty() { Err(Error::NoAnswer) } else { Ok(crate::identity::pem_encode("CERTIFICATE", &der)) }
}
