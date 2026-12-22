// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The certificate this server shows to a PC, and the certificate helpers pairing needs.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use getrandom::SysRng;
use getrandom::rand_core::UnwrapErr;
use rcgen::{CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, KeyPair, KeyUsagePurpose, SerialNumber};
use rsa::pkcs1v15::{Signature, SigningKey, VerifyingKey};
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey};
use rsa::signature::{SignatureEncoding, Signer, Verifier};
use rsa::traits::PublicKeyParts;
use rsa::{RsaPrivateKey, RsaPublicKey};
use sha2::Sha256;
use x509_cert::Certificate;
use x509_cert::der::{Decode, Encode};

use crate::error::{Error, Result};
use crate::util::{hex_encode, random};

/// How this server appears in the PC's list of paired devices.
pub const DEVICE_NAME: &str = "WittyMediaServer";

/// The certificate this server shows to a PC. The PC trusts a client by its certificate, so the
/// private key is what stands between anyone else and the PC's games: it stays in a file of its
/// own, never in a database or an API answer.
#[derive(Clone)]
pub struct Identity {
    /// 16 hex characters, sent as `uniqueid`.
    pub id: String,
    /// The certificate in PEM form, sent to the PC when pairing.
    pub cert_pem: Vec<u8>,
    /// The folder it's kept in, if it was loaded from one.
    pub dir: Option<PathBuf>,
    pub(crate) cert_der: Vec<u8>,
    pub(crate) key_der: Vec<u8>,
    pub(crate) key: Arc<RsaPrivateKey>,
    pub(crate) signature: Vec<u8>,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity").field("id", &self.id).field("dir", &self.dir).finish_non_exhaustive()
    }
}

fn other(e: impl std::fmt::Display) -> Error {
    Error::msg(e.to_string())
}

/// Makes an RSA certificate for `cn`, valid from an hour ago for `days` days.
pub(crate) fn make_cert(key: &RsaPrivateKey, cn: &str, days: i64, client: bool, ip_san: bool) -> Result<Vec<u8>> {
    let pk8 = key.to_pkcs8_der().map_err(other)?;
    let der = rustls::pki_types::PrivatePkcs8KeyDer::from(pk8.as_bytes().to_vec());
    let pair = KeyPair::from_pkcs8_der_and_sign_algo(&der, &rcgen::PKCS_RSA_SHA256).map_err(other)?;
    let mut params = CertificateParams::new(if ip_san { vec!["127.0.0.1".to_string()] } else { vec![] }).map_err(other)?;
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, cn);
    params.distinguished_name = dn;
    let now = time::OffsetDateTime::now_utc();
    params.not_before = now - time::Duration::hours(1);
    params.not_after = now + time::Duration::days(days);
    let mut serial = random::<16>();
    serial[0] &= 0x7f;
    serial[0] |= 0x01;
    params.serial_number = Some(SerialNumber::from_slice(&serial));
    if client {
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    }
    Ok(params.self_signed(&pair).map_err(other)?.der().to_vec())
}

/// Finds the first PEM block's bytes, ignoring anything before it as a PEM reader does.
pub(crate) fn pem_decode(pem: &[u8]) -> Option<Vec<u8>> {
    let s = std::str::from_utf8(pem).ok()?;
    let start = s.find("-----BEGIN ")?;
    let end_marker = s[start..].find("-----END ")? + start;
    let end = s[end_marker + 9..].find("-----")? + end_marker + 9 + 5;
    pem_rfc7468::decode_vec(&s.as_bytes()[start..end]).ok().map(|(_, v)| v)
}

pub(crate) fn pem_encode(label: &'static str, der: &[u8]) -> Vec<u8> {
    pem_rfc7468::encode_string(label, pem_rfc7468::LineEnding::LF, der).unwrap_or_default().into_bytes()
}

/// The signature bytes of a certificate: pairing mixes them into its hashes.
pub(crate) fn cert_signature(der: &[u8]) -> Option<Vec<u8>> {
    let c = Certificate::from_der(der).ok()?;
    Some(c.signature().raw_bytes().to_vec())
}

/// Checks that `sig` signs `msg` (with SHA-256) under the certificate's key.
pub(crate) fn verify_signed(cert_der: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    let Ok(c) = Certificate::from_der(cert_der) else { return false };
    let spki = &c.tbs_certificate().subject_public_key_info();
    const EC: &str = "1.2.840.10045.2.1";
    const RSA: &str = "1.2.840.113549.1.1.1";
    match spki.algorithm.oid.to_string().as_str() {
        RSA => {
            let Ok(spki_der) = spki.to_der() else { return false };
            let Ok(pubkey) = RsaPublicKey::from_public_key_der(&spki_der) else { return false };
            let Ok(sig) = Signature::try_from(sig) else { return false };
            VerifyingKey::<Sha256>::new(pubkey).verify(msg, &sig).is_ok()
        }
        EC => {
            use ring::signature::{ECDSA_P256_SHA256_ASN1, ECDSA_P384_SHA256_ASN1, UnparsedPublicKey};
            let curve = spki.algorithm.parameters.as_ref().and_then(|p| p.decode_as::<x509_cert::der::asn1::ObjectIdentifier>().ok());
            let alg = match curve.map(|c| c.to_string()).as_deref() {
                Some("1.2.840.10045.3.1.7") => &ECDSA_P256_SHA256_ASN1,
                Some("1.3.132.0.34") => &ECDSA_P384_SHA256_ASN1,
                _ => return false,
            };
            UnparsedPublicKey::new(alg, spki.subject_public_key.raw_bytes()).verify(msg, sig).is_ok()
        }
        _ => false,
    }
}

/// Signs `msg` with SHA-256 and PKCS#1 v1.5.
pub(crate) fn sign(key: &RsaPrivateKey, msg: &[u8]) -> Vec<u8> {
    SigningKey::<Sha256>::new(key.clone()).sign(msg).to_vec()
}

/// SHA-256 of a certificate in PEM form, in hex, for showing to an admin. Empty if it isn't one.
pub fn cert_fingerprint(cert_pem: &[u8]) -> String {
    use sha2::Digest;
    let Some(der) = pem_decode(cert_pem) else { return String::new() };
    if Certificate::from_der(&der).is_err() {
        return String::new();
    }
    hex_encode(&Sha256::digest(&der))
}

impl Identity {
    /// Makes a new certificate. GameStream expects RSA, and a PC keeps a certificate for as long
    /// as it stays paired, so this one lasts twenty years.
    pub fn new() -> Result<Identity> {
        let key = RsaPrivateKey::new(&mut UnwrapErr(SysRng), 2048).map_err(other)?;
        let der = make_cert(&key, DEVICE_NAME, 365 * 20 + 5, true, false)?;
        Identity::from_parts(
            hex_encode(&random::<8>()),
            pem_encode("CERTIFICATE", &der),
            pem_encode("PRIVATE KEY", key.to_pkcs8_der().map_err(other)?.as_bytes()),
        )
    }

    fn from_parts(id: String, cert_pem: Vec<u8>, key_pem: Vec<u8>) -> Result<Identity> {
        let cert_der = pem_decode(&cert_pem).ok_or_else(|| Error::msg("the identity's certificate isn't PEM"))?;
        let key_der = pem_decode(&key_pem).ok_or_else(|| Error::msg("the identity's key isn't PEM"))?;
        let cert = Certificate::from_der(&cert_der).map_err(other)?;
        let key = RsaPrivateKey::from_pkcs8_der(&key_der).map_err(|_| Error::msg("the rig identity's key is not RSA"))?;
        let spki = cert.tbs_certificate().subject_public_key_info().to_der().map_err(other)?;
        let public = RsaPublicKey::from_public_key_der(&spki).map_err(|_| Error::msg("the rig identity's certificate is not RSA"))?;
        if public.n() != key.n() || public.e() != key.e() {
            return Err(Error::msg("the identity's certificate doesn't belong to its key"));
        }
        Ok(Identity {
            id: id.trim().to_string(),
            cert_pem,
            dir: None,
            signature: cert.signature().raw_bytes().to_vec(),
            cert_der,
            key_der,
            key: Arc::new(key),
        })
    }

    /// Reads the identity kept in `dir`, making one the first time. The key file is readable only
    /// by this server's account where the system allows it.
    pub fn load_or_create(dir: impl AsRef<Path>) -> Result<Identity> {
        let dir = dir.as_ref();
        let (id_path, cert_path, key_path) = (dir.join("client.id"), dir.join("client.crt"), dir.join("client.key"));
        let (id, cert, key) = (fs::read(&id_path), fs::read(&cert_path), fs::read(&key_path));
        if let (Ok(id), Ok(cert), Ok(key)) = (&id, &cert, &key) {
            let mut got = Identity::from_parts(String::from_utf8_lossy(id).into_owned(), cert.clone(), key.clone())?;
            got.dir = Some(dir.to_path_buf());
            return Ok(got);
        }
        if let Err(e) = &id
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(other(e));
        }
        fs::create_dir_all(dir).map_err(other)?;
        restrict_dir(dir);
        let mut n = Identity::new()?;
        // The ID goes last: a crash part-way makes a new identity next time rather than a
        // half-written one being trusted.
        write_secret(&key_path, &pem_encode("PRIVATE KEY", &n.key_der)).map_err(other)?;
        write_secret(&cert_path, &n.cert_pem).map_err(other)?;
        write_secret(&id_path, n.id.as_bytes()).map_err(other)?;
        n.dir = Some(dir.to_path_buf());
        Ok(n)
    }
}

#[cfg(unix)]
fn restrict_dir(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
}
#[cfg(not(unix))]
fn restrict_dir(_: &Path) {}

fn write_secret(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(format!("tmp{}", hex_encode(&random::<4>())));
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600); // Windows has no such mode: the data folder's permissions apply there
    }
    let r = o.open(&tmp).and_then(|mut f| f.write_all(data).and_then(|()| f.sync_all())).and_then(|()| fs::rename(&tmp, path));
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}
