// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The PC's web interface, used for one thing: typing a PIN for another device, so an admin at
//! the couch needn't walk to the PC. It takes the PC's own sign-in, which can run any command on
//! that PC, so it is passed through once and never kept, and only ever sent to the certificate
//! pinned at pairing. The first pairing can't use this, as there is no pinned certificate to send
//! it to yet.

use serde_json::{Value, json};

use crate::client::{Client, MAX_ANSWER, OFFSET_WEB};
use crate::error::{Error, Result};
use crate::http::{QUESTION_TIMEOUT, Request};
use crate::identity::DEVICE_NAME;
use crate::pair::valid_pin;
use crate::util::{Ctx, Query, base64};

impl Client {
    /// Gives the PC a PIN for a device that is waiting to pair. Newer versions name each waiting
    /// device; older ones take the PIN for whichever is waiting.
    pub async fn submit_pin(&self, user: &str, password: &str, pin: &str, device_name: &str) -> Result<()> {
        if !valid_pin(pin) {
            return Err(Error::msg("A PIN is four digits"));
        }
        if device_name.len() > 128 {
            return Err(Error::msg("That device name is too long"));
        }
        if self.cert_is_empty() {
            return Err(Error::NotPaired);
        }
        let ctx = Ctx::default().within(3 * QUESTION_TIMEOUT);
        let auth = format!("Basic {}", base64(format!("{user}:{password}").as_bytes()));
        let call = |method: &'static str, payload: Option<Vec<u8>>| {
            let mut req = Request::get("/api/pin", Query::default());
            req.method = method;
            req.strict = false;
            req.headers.push(("Authorization", auth.clone()));
            if payload.is_some() {
                req.headers.push(("Content-Type", "application/json".into()));
            }
            req.body = payload;
            let ctx = ctx.clone();
            async move {
                let r = self.pinned_request(&ctx, self.pinned_pem(), false, self.port_at(OFFSET_WEB), req, MAX_ANSWER).await?;
                Ok::<_, Error>((r.status, r.body))
            }
        };
        let (code, data) = call("GET", None).await?;
        let mut send = json!({"pin": pin, "name": if device_name.is_empty() { "Streaming app" } else { device_name }});
        match code {
            200 => {
                let v: Value = serde_json::from_slice(&data).map_err(|_| Error::BadAnswer)?;
                let list = match v.get("pairings") {
                    None | Some(Value::Null) => vec![],
                    Some(Value::Array(a)) => a.clone(),
                    Some(_) => return Err(Error::BadAnswer),
                };
                let (mut id, mut matches) = (String::new(), 0);
                for p in &list {
                    let name = p.get("name").and_then(Value::as_str).unwrap_or("");
                    if name == DEVICE_NAME {
                        continue; // this server's own pairing is never finished this way
                    }
                    if device_name.is_empty() || name == device_name {
                        id = p.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        matches += 1;
                    }
                }
                match matches {
                    0 => return Err(Error::NoPending),
                    1 => {}
                    _ => return Err(Error::ManyWait),
                }
                send["pairing_id"] = Value::String(id);
            }
            401 | 302 | 303 => return Err(Error::WebSignIn),
            403 => return Err(Error::WebDenied),
            404 | 405 => {} // an older PC
            _ => return Err(Error::BadAnswer),
        }
        let (code, data) = call("POST", Some(serde_json::to_vec(&send).map_err(|_| Error::BadAnswer)?)).await?;
        match code {
            200 => {}
            401 => return Err(Error::WebSignIn),
            403 => return Err(Error::WebDenied),
            _ => return Err(Error::BadAnswer),
        }
        let v: Value = serde_json::from_slice(&data).map_err(|_| Error::BadAnswer)?;
        if v.get("status").and_then(Value::as_bool).unwrap_or(false) { Ok(()) } else { Err(Error::WrongPin) }
    }
}
