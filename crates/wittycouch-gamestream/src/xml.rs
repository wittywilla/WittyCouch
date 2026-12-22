// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Reading the XML envelope every answer from the PC comes in.

use roxmltree::{Document, Node};

use crate::error::{Error, Result};
use crate::util::clip;

pub(crate) fn parse(body: &[u8]) -> Result<Document<'_>> {
    let text = std::str::from_utf8(body).map_err(|_| Error::BadAnswer)?;
    Document::parse(text).map_err(|_| Error::BadAnswer)
}

/// The text of the last child called `name` directly under `node`, if there is one.
pub(crate) fn child_text(node: Node<'_, '_>, name: &str) -> Option<String> {
    node.children().rfind(|c| c.is_element() && c.tag_name().name() == name).map(text)
}

fn text(n: Node<'_, '_>) -> String {
    n.children().filter(|c| c.is_text()).filter_map(|c| c.text()).collect()
}

/// A number child: missing or empty is zero, as an XML decoder gives, and anything else that
/// isn't a number means the answer isn't from a game-stream server.
pub(crate) fn child_int(node: Node<'_, '_>, name: &str) -> Result<i64> {
    match child_text(node, name) {
        None => Ok(0),
        Some(s) if s.trim().is_empty() => Ok(0),
        Some(s) => s.trim().parse().map_err(|_| Error::BadAnswer),
    }
}

/// Checks the status the PC put on its answer. An answer without a status code is not from a
/// game-stream server, whatever its outer element is called.
pub(crate) fn check_status(root: Node<'_, '_>) -> Result<()> {
    let code: i32 = match root.attribute("status_code") {
        None => 0,
        Some(s) => s.trim().parse().map_err(|_| Error::BadAnswer)?,
    };
    match code {
        200 => Ok(()),
        401 => Err(Error::NotPaired),
        0 => Err(Error::BadAnswer),
        code => Err(Error::Status { code, message: clip(root.attribute("status_message").unwrap_or(""), 200) }),
    }
}

/// The unclipped status message and code, for the few places that look at them first.
pub(crate) fn status_parts(root: Node<'_, '_>) -> (i32, String) {
    (
        root.attribute("status_code").and_then(|s| s.trim().parse().ok()).unwrap_or(0),
        root.attribute("status_message").unwrap_or("").to_string(),
    )
}
