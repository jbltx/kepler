//! The wire between a client and a server, as
//! [decision 6](../../../docs/decisions/0006-transport.md) says.
//!
//! - Joining goes on the ordered stream: the client says hello, the server welcomes or refuses it.
//! - Inputs with their tick, acknowledgements, snapshot deltas of `kepler-delta` and the clock sync
//!   go as datagrams, which are sent again or replaced anyway. A delta too large for one datagram
//!   goes as a message.
//! - Something for the game that must arrive goes as a message, on a stream of its own.
//!
//! [`Server`] and [`Client`] do no I/O and read no clock. Each call takes the connection, a
//! [`Transport`], and the time in microseconds. The network simulator of `kepler-netsim`
//! implements the trait, so tests run without sockets. So do the real ones: [`socket`] natively,
//! through wtransport, and `browser` in wasm32, through the browser's own `WebTransport`.
//!
//! ```text
//! client                                   server
//! client.join(link, now)          ──►      server.connect() and server.receive(player, link, now)
//!                                 ◄──      Welcome: the player and the server's clock
//! client.input(tick, bytes)
//! client.send(link, now)          ──►      Event::Input { tick, bytes }, in the order sent
//!                                 ◄──      server.send_snapshot(player, link, &encoder)
//! ClientEvent::Snapshot(rebuilt), world.load(rebuilt.snapshot())
//! client.keep(link, rebuilt)      ──►      the next delta is against it
//! ```

#[cfg(target_arch = "wasm32")]
pub mod browser;
mod client;
mod clock;
mod frame;
mod message;
mod server;
#[cfg(not(target_arch = "wasm32"))]
pub mod socket;

use std::fmt;

pub use client::{Client, ClientEvent};
pub use clock::{Clock, SAMPLES};
pub use kepler_netsim::{Channel, Received, SendError, Transport};
pub use message::{Input, MAX_INPUT, Message, Refusal, Welcome};
pub use server::{Event, Server};

/// Goes up when a client and a server of different versions can't understand each other.
pub const VERSION: u32 = 1;

/// Microseconds, on the clock of whoever passes it. Neither side reads a clock itself.
pub type Time = u64;

/// A client that connected to a server, numbered by the server from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Player(pub u32);

impl fmt::Display for Player {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "player {}", self.0)
    }
}

/// What went wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The transport refused to send.
    Send(SendError),
    /// The bytes that arrived aren't a message.
    Damaged(&'static str),
    /// A message that the other side may not send now, such as inputs before a hello. It was
    /// dropped.
    Unexpected(&'static str),
    /// A snapshot delta that can't be rebuilt.
    Delta(kepler_delta::Error),
    /// An input longer than [`MAX_INPUT`].
    InputTooLong { len: usize },
    /// The server acknowledged none of the client's last inputs, which the client keeps sending.
    TooManyInputs { most: usize },
    /// The client hasn't joined yet, or was refused.
    NotJoined,
    /// The server has no such player.
    NoPlayer(Player),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Send(e) => write!(f, "can't send: {e}"),
            Error::Damaged(why) => write!(f, "a damaged message: {why}"),
            Error::Unexpected(why) => write!(f, "an unexpected message: {why}"),
            Error::Delta(e) => write!(f, "a snapshot delta: {e}"),
            Error::InputTooLong { len } => {
                write!(f, "an input of {len} bytes, more than {MAX_INPUT}")
            }
            Error::TooManyInputs { most } => write!(
                f,
                "{most} inputs that the server hasn't acknowledged: is it still there?"
            ),
            Error::NotJoined => write!(f, "the client hasn't joined"),
            Error::NoPlayer(player) => write!(f, "the server has no {player}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<SendError> for Error {
    fn from(e: SendError) -> Self {
        Error::Send(e)
    }
}

impl From<kepler_delta::Error> for Error {
    fn from(e: kepler_delta::Error) -> Self {
        Error::Delta(e)
    }
}

/// Sends a message on the channel, or as a message if a datagram is too large for the transport.
/// A snapshot is worth only until the next one, so the transport may replace one that waits.
fn send(transport: &mut impl Transport, channel: Channel, message: &Message) -> Result<(), Error> {
    let bytes = message.encode();
    if channel == Channel::Datagram && bytes.len() > transport.max_datagram() {
        if matches!(message, Message::Snapshot { .. }) {
            transport.send_latest(bytes)?;
        } else {
            transport.send(Channel::Message, bytes)?;
        }
    } else {
        transport.send(channel, bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_say_what_happened() {
        let errors = [
            Error::Send(SendError::TooLarge { len: 2, max: 1 }),
            Error::Damaged("too short"),
            Error::Unexpected("inputs before a hello"),
            Error::Delta(kepler_delta::Error::NoBaseline { tick: 3 }),
            Error::InputTooLong { len: 600 },
            Error::TooManyInputs { most: 256 },
            Error::NotJoined,
            Error::NoPlayer(Player(4)),
        ];
        let texts: Vec<String> = errors.iter().map(ToString::to_string).collect();
        assert_eq!(
            texts,
            [
                "can't send: a datagram of 2 bytes is larger than one packet, 1 bytes: send a message",
                "a damaged message: too short",
                "an unexpected message: inputs before a hello",
                "a snapshot delta: the snapshot of tick 3 isn't kept",
                "an input of 600 bytes, more than 512",
                "256 inputs that the server hasn't acknowledged: is it still there?",
                "the client hasn't joined",
                "the server has no player 4",
            ]
        );
        assert_eq!(
            Error::from(kepler_delta::Error::Damaged("x")),
            Error::Delta(kepler_delta::Error::Damaged("x"))
        );
    }
}
