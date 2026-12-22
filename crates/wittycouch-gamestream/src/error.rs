// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Why something failed. Every message here can be shown to a person as it is.

use std::fmt;

/// Why a request to a PC, or an action on an address, failed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The PC is on, but nothing listens on the server's port.
    Refused,
    /// The PC didn't answer in time.
    NoAnswer,
    /// Something other than the pinned PC answered on the encrypted port.
    CertChanged,
    /// The PC doesn't trust this identity, or no certificate was pinned yet.
    NotPaired,
    /// The answer wasn't from a game-stream server.
    BadAnswer,
    /// The address policy refused the connection. Holds the reason.
    Blocked(String),
    /// Another game is already running.
    Busy,
    /// A refusal from the server, with its own message.
    Status {
        /// The server's status code.
        code: i32,
        /// The server's message, clipped.
        message: String,
    },
    /// The PIN was wrong, or not four digits.
    WrongPin,
    /// The server is already pairing with something.
    AlreadyPairing,
    /// Nobody typed the PIN in time.
    PairTimedOut,
    /// The PC's server is too old to pair with.
    TooOld,
    /// Something on the network posed as the PC.
    Imposter,
    /// The web interface refused the user name or password.
    WebSignIn,
    /// The web interface refused this server's address.
    WebDenied,
    /// No device is waiting to pair.
    NoPending,
    /// Several devices are waiting to pair.
    ManyWait,
    /// What was typed isn't a computer's name or address.
    BadAddress,
    /// The caller cancelled.
    Cancelled,
    /// Any other reason, already worded for a person.
    Message(String),
}

impl Error {
    /// A plain message error.
    pub fn msg(s: impl Into<String>) -> Self {
        Error::Message(s.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Refused => f.write_str("the PC is on, but its game-streaming host isn't running"),
            Error::NoAnswer => f.write_str("the PC isn't answering: it's asleep, off or not on this network"),
            Error::CertChanged => f.write_str("something other than the PC you paired with answered: its certificate is different"),
            Error::NotPaired => f.write_str("the PC no longer trusts this server. Pair it again"),
            Error::BadAnswer => f.write_str("the PC answered with something that isn't from a game-streaming host"),
            Error::Blocked(why) if why.is_empty() => f.write_str("that address isn't allowed"),
            Error::Blocked(why) => write!(f, "that address isn't allowed: {why}"),
            Error::Busy => f.write_str("another game is running on the PC"),
            Error::Status { code, message } => write!(f, "The host said: {message} ({code})"),
            Error::WrongPin => f.write_str("That PIN didn't match. Try again, typing the PIN shown here into Sunshine"),
            Error::AlreadyPairing => f.write_str("The PC is already pairing with something. Finish or cancel that first"),
            Error::PairTimedOut => f.write_str("Nobody typed the PIN into Sunshine in time. Start again when you're at the PC"),
            Error::TooOld => f.write_str("This PC is running a game-streaming host that is too old. Install a current Sunshine"),
            Error::Imposter => f.write_str("Something on your network tried to pose as this PC, so pairing was stopped"),
            Error::WebSignIn => f.write_str("The game-streaming host didn't accept that user name and password"),
            Error::WebDenied => f.write_str(
                "The game-streaming host's web page refused this server. Its setting \"Origin Web UI Allowed\" has to include your network",
            ),
            Error::NoPending => f.write_str("No device is waiting to pair. Start pairing on the device first, then type its PIN here"),
            Error::ManyWait => f.write_str("Several devices are waiting to pair. Type the device's name as Sunshine shows it"),
            Error::BadAddress => f.write_str("Type just the PC's name or IP address, like 192.168.1.20 or gaming-pc"),
            Error::Cancelled => f.write_str("cancelled"),
            Error::Message(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for Error {}

/// Shorthand for results in this crate.
pub type Result<T> = std::result::Result<T, Error>;
