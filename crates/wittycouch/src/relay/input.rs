// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What a browser sends over the stream's data channel. Each message is a type byte and a body, in
//! the protocol of PROTOCOL.md in WittyCouchHost, which the page's `input.ts` writes. These are the
//! only messages there are, with their exact sizes: a browser can't send anything else, and in
//! particular can't start or end anything this way.

use wittycouch_host::{ControllerState, Input};

/// A controller's whole state.
pub const CMD_PAD: u8 = 65;
/// Relative mouse motion.
pub const CMD_MOUSE_MOVE: u8 = 66;
/// A mouse button.
pub const CMD_MOUSE_BUTTON: u8 = 67;
/// A key.
pub const CMD_KEY: u8 = 68;
/// Vertical scroll.
pub const CMD_SCROLL: u8 = 69;
/// A key frame, please.
pub const CMD_IDR: u8 = 70;
/// An absolute pointer position.
pub const CMD_MOUSE_POSITION: u8 = 72;
/// Text.
pub const CMD_TEXT: u8 = 73;
/// Horizontal scroll.
pub const CMD_HSCROLL: u8 = 74;

/// The most text one message may hold.
pub const MAX_TEXT: usize = 256;
/// The most controllers a browser may use.
pub const MAX_PADS: u8 = 4;

fn i16_at(b: &[u8], i: usize) -> i16 {
    i16::from_le_bytes([b[i], b[i + 1]])
}

/// Reads one message of a browser's, if it is a valid one.
pub fn parse(m: &[u8]) -> Option<Input> {
    let (&kind, body) = m.split_first()?;
    let size = |n: usize| (body.len() == n).then_some(());
    Some(match kind {
        CMD_PAD => {
            size(18)?;
            if body[0] >= MAX_PADS {
                return None;
            }
            Input::Controller(ControllerState {
                controller: i16::from(body[0]),
                active_mask: i16_at(body, 2),
                buttons: i32::from_le_bytes([body[4], body[5], body[6], body[7]]),
                left_trigger: body[8],
                right_trigger: body[9],
                left_x: i16_at(body, 10),
                left_y: i16_at(body, 12),
                right_x: i16_at(body, 14),
                right_y: i16_at(body, 16),
            })
        }
        CMD_MOUSE_MOVE => {
            size(4)?;
            Input::MouseMove { dx: i16_at(body, 0), dy: i16_at(body, 2) }
        }
        CMD_MOUSE_BUTTON => {
            size(2)?;
            let (action, button) = (body[0], body[1]);
            if !matches!(action, 7 | 8) || !(1..=5).contains(&button) {
                return None;
            }
            Input::MouseButton { action, button }
        }
        CMD_KEY => {
            size(4)?;
            let action = body[2];
            if !matches!(action, 3 | 4) {
                return None;
            }
            Input::Key { code: u16::from_le_bytes([body[0], body[1]]), action, modifiers: body[3] }
        }
        CMD_SCROLL => {
            size(2)?;
            Input::Scroll(i16_at(body, 0))
        }
        CMD_HSCROLL => {
            size(2)?;
            Input::HScroll(i16_at(body, 0))
        }
        CMD_IDR => {
            size(0)?;
            Input::RequestKeyFrame
        }
        CMD_MOUSE_POSITION => {
            size(8)?;
            Input::MousePosition { x: i16_at(body, 0), y: i16_at(body, 2), width: i16_at(body, 4), height: i16_at(body, 6) }
        }
        CMD_TEXT => {
            if body.is_empty() || body.len() > MAX_TEXT || std::str::from_utf8(body).is_err() {
                return None;
            }
            Input::Text(body.to_vec())
        }
        _ => return None,
    })
}
