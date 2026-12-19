// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Pairing, as GameStream defines it. A person types a four-digit PIN into the PC; both sides
//! prove they know it without sending it, and swap certificates. From then on each recognises
//! the other by certificate alone.
//!
//! The PIN is short, so a listener who saved these messages could try all 10,000. That is the
//! protocol's limit, shared by every client of it, and why the guide says to pair on your home
//! network. A wrong PIN never completes, so it can't be guessed against a PC.

use std::time::{Duration, Instant};

use aes::Aes128;
use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use roxmltree::Node;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::client::{Client, MAX_ANSWER, OFFSET_HTTPS};
use crate::error::{Error, Result};
use crate::http::{QUESTION_TIMEOUT, Request};
use crate::identity::{DEVICE_NAME, cert_signature, pem_decode, pem_encode, sign, verify_signed};
use crate::util::{CancelToken, Ctx, Query, hex_decode, hex_encode, random};
use crate::xml;

/// How long someone gets to walk to the PC and type the PIN.
pub const PAIR_TIMEOUT: Duration = Duration::from_secs(3 * 60);

/// Makes the four digits a person types into the PC.
pub fn new_pin() -> String {
    loop {
        let n = u32::from_le_bytes(random::<4>());
        if n < 4_294_960_000 {
            return format!("{:04}", n % 10000);
        }
    }
}

/// Exactly four digits.
pub fn valid_pin(pin: &str) -> bool {
    pin.len() == 4 && pin.bytes().all(|b| b.is_ascii_digit())
}

/// What a pairing step answers with.
#[derive(Default)]
struct PairAnswer {
    plain_cert: String,
    challenge_response: String,
    pairing_secret: String,
}

fn pair_answer(body: &[u8]) -> Result<PairAnswer> {
    let doc = xml::parse(body)?;
    let root: Node = doc.root_element();
    let text = |n: &str| xml::child_text(root, n).unwrap_or_default();
    let paired = text("paired");
    let a =
        PairAnswer { plain_cert: text("plaincert"), challenge_response: text("challengeresponse"), pairing_secret: text("pairingsecret") };
    xml::check_status(root)?;
    if paired != "1" {
        return Err(Error::WrongPin);
    }
    Ok(a)
}

/// AES-ECB, which is how GameStream protects the pairing messages. ECB has well known weaknesses;
/// each message here is short and random, and the protocol leaves no choice.
pub(crate) fn aes_ecb(key: &[u8], data: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    let cipher = Aes128::new_from_slice(key).map_err(|_| Error::BadAnswer)?;
    if !data.len().is_multiple_of(16) {
        return Err(Error::BadAnswer);
    }
    let mut out = data.to_vec();
    for chunk in out.chunks_mut(16) {
        let b = GenericArray::from_mut_slice(chunk);
        if encrypt { cipher.encrypt_block(b) } else { cipher.decrypt_block(b) }
    }
    Ok(out)
}

fn sha256(parts: &[&[u8]]) -> Vec<u8> {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().to_vec()
}

fn at_least(s: &str, n: i64) -> bool {
    s.parse::<i64>().is_ok_and(|v| v >= n)
}

impl Client {
    /// Runs the whole exchange within [`PAIR_TIMEOUT`]. The first request waits, with the
    /// connection held open, until someone types the PIN into the PC, the time runs out or `cancel`
    /// is cancelled. Returns the PC's certificate in PEM form, ready to pin.
    pub async fn pair(&self, pin: &str, cancel: &CancelToken) -> Result<Vec<u8>> {
        self.pair_within(pin, PAIR_TIMEOUT, cancel).await
    }

    /// [`pair`](Self::pair) with a time limit of the caller's choosing.
    pub async fn pair_within(&self, pin: &str, limit: Duration, cancel: &CancelToken) -> Result<Vec<u8>> {
        self.pair_named(pin, DEVICE_NAME, limit, cancel).await
    }

    /// Pairs under another device name, which is how a test plays a second device.
    pub async fn pair_named(&self, pin: &str, device: &str, limit: Duration, cancel: &CancelToken) -> Result<Vec<u8>> {
        let ctx = Ctx { deadline: Some(Instant::now() + limit), cancel: Some(cancel.clone()) };
        let identity = self.identity().cloned().ok_or(Error::NotPaired)?;
        if !valid_pin(pin) {
            return Err(Error::WrongPin);
        }
        let info = self.hello_within(&ctx).await?;
        if !at_least(info.version.split('.').next().unwrap_or(""), 7) {
            return Err(Error::TooOld);
        }
        let salt = random::<16>();
        let key = sha256(&[&salt, pin.as_bytes()])[..16].to_vec();

        let step = |extra: Query| {
            let mut q = self.params();
            q.set("devicename", device);
            q.set("updateState", "1");
            q.0.extend(extra.0);
            let ctx = ctx.clone();
            async move {
                let body = self.plain(&ctx, "/pair", q, MAX_ANSWER).await?;
                pair_answer(&body)
            }
        };

        // 1. Offer our certificate. The PC holds this request until the PIN is typed.
        let mut q = Query::default();
        q.set("phrase", "getservercert");
        q.set("salt", hex_encode(&salt));
        q.set("clientcert", hex_encode(&identity.cert_pem));
        let a = match step(q).await {
            Ok(a) => a,
            Err(Error::Status { code: 408, .. }) => return Err(Error::PairTimedOut),
            Err(Error::Status { code: 409 | 503, .. }) => return Err(Error::AlreadyPairing),
            Err(Error::NoAnswer) if ctx.done() => return Err(Error::PairTimedOut),
            Err(e) => return Err(e),
        };
        if a.plain_cert.is_empty() {
            return Err(Error::AlreadyPairing);
        }
        let cert_pem = hex_decode(&a.plain_cert).ok_or(Error::BadAnswer)?;
        let server_der = pem_decode(&cert_pem).ok_or(Error::BadAnswer)?;
        let server_sig = cert_signature(&server_der).ok_or(Error::BadAnswer)?;

        // 2. Challenge it: only someone who knows the PIN can answer.
        let challenge = random::<16>();
        let mut q = Query::default();
        q.set("clientchallenge", hex_encode(&aes_ecb(&key, &challenge, true)?));
        let a = step(q).await?;
        let raw = hex_decode(&a.challenge_response).filter(|r| r.len() >= 32 + 16).ok_or(Error::BadAnswer)?;
        let dec = aes_ecb(&key, &raw[..raw.len() / 16 * 16], false).map_err(|_| Error::BadAnswer)?;
        let (server_hash, server_challenge) = (&dec[..32], &dec[32..48]);

        // 3. Answer its challenge, committing to our own secret.
        let secret = random::<16>();
        let h = sha256(&[server_challenge, &identity.signature, &secret]);
        let mut q = Query::default();
        q.set("serverchallengeresp", hex_encode(&aes_ecb(&key, &h, true)?));
        let a = step(q).await?;
        let pairing = hex_decode(&a.pairing_secret).filter(|p| p.len() > 16).ok_or(Error::BadAnswer)?;
        let (server_secret, server_signature) = pairing.split_at(16);

        // Its secret must be signed by the certificate it offered, or someone in the middle has
        // swapped the certificate.
        if !verify_signed(&server_der, server_secret, server_signature) {
            return Err(Error::Imposter);
        }
        // And its first answer must prove it knew the PIN.
        let want = sha256(&[&challenge, &server_sig, server_secret]);
        if !bool::from(want.ct_eq(server_hash)) {
            return Err(Error::WrongPin);
        }

        // 4. Prove we hold our key.
        let sig = sign(&identity.key, &secret);
        let mut both = secret.to_vec();
        both.extend_from_slice(&sig);
        let mut q = Query::default();
        q.set("clientpairingsecret", hex_encode(&both));
        step(q).await?;

        // 5. The same again over TLS to the certificate we now trust, which is the first time the
        // PC checks our certificate.
        let mut q = self.params();
        q.set("devicename", device);
        q.set("updateState", "1");
        q.set("phrase", "pairchallenge");
        let res = self.pinned_request(&ctx, &cert_pem, true, self.port_at(OFFSET_HTTPS), Request::get("/pair", q), MAX_ANSWER).await?;
        pair_answer(&res.body)?;
        Ok(pem_encode("CERTIFICATE", &server_der))
    }

    async fn hello_within(&self, ctx: &Ctx) -> Result<crate::client::Info> {
        let ctx = ctx.within(QUESTION_TIMEOUT);
        let body = self.plain(&ctx, "/serverinfo", self.params(), MAX_ANSWER).await?;
        crate::client::parse_info(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins() {
        for pin in ["", "123", "12345", "12a4", "١٢٣٤"] {
            assert!(!valid_pin(pin), "{pin:?}");
        }
        assert!(valid_pin("0042"));
        for _ in 0..200 {
            assert!(valid_pin(&new_pin()));
        }
    }

    #[test]
    fn ecb_round_trip() {
        let key = [7u8; 16];
        let data = [9u8; 32];
        let enc = aes_ecb(&key, &data, true).unwrap();
        assert_ne!(enc, data);
        assert_eq!(aes_ecb(&key, &enc, false).unwrap(), data);
        assert_eq!(aes_ecb(&key, &data[..5], true), Err(Error::BadAnswer));
    }
}
