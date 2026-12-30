//! The messages and their bytes.
//!
//! A message is one byte for its kind, then its fields, little-endian. The bytes come from the
//! network, so reading them checks every length before it allocates, and a message must use all
//! of its bytes.

use crate::{Error, Player, Time};

/// The first bytes of a hello, so that a server tells Kepler's clients from anything else.
const MAGIC: [u8; 4] = *b"KWIR";

/// The most bytes one input may have. An input is a button or a decision, not a file.
pub const MAX_INPUT: usize = 512;

/// What one input costs in an [`Message::Inputs`] besides its bytes: its tick and its length.
pub(crate) const INPUT_HEAD: usize = 10;
/// What an [`Message::Inputs`] costs besides its inputs: its kind, its first number and its count.
pub(crate) const INPUTS_HEAD: usize = 11;

/// Why a server refused a client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The client speaks another version of the wire, which the server names.
    Version { server: u32 },
    /// The server has as many players as it takes.
    Full,
}

/// An input for one tick, as the game encodes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    pub tick: u64,
    pub bytes: Vec<u8>,
}

/// Everything the client and the server say to each other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// Client to server, first, on the ordered stream: the client's version of the wire, and its
    /// time, which the welcome sends back.
    Hello { version: u32, sent: Time },
    /// Server to client, on the ordered stream: the client joined.
    Welcome(Welcome),
    /// Server to client, on the ordered stream: the client didn't join.
    Refused(Refusal),
    /// Client to server, a datagram: inputs numbered from `first` on. Each client numbers its
    /// inputs from 0 and sends those the server didn't acknowledge yet in each datagram, so a lost
    /// datagram loses nothing.
    Inputs { first: u64, inputs: Vec<Input> },
    /// Client to server, a datagram: the client kept the snapshot of this tick. Deltas may use it.
    Ack { tick: u64 },
    /// Server to client: a delta of `kepler-delta`, and how many inputs the server has from this
    /// client. A datagram, or a message if it doesn't fit one.
    Snapshot { inputs: u64, delta: Vec<u8> },
    /// Client to server, a datagram: the client's time.
    Ping { sent: Time },
    /// Server to client, a datagram: the ping's time, and the server's when it answered.
    Pong { sent: Time, time: Time },
    /// Either way, on a stream of its own: something for the game that must arrive, such as chat.
    Reliable(Vec<u8>),
}

/// What a client learns when it joins: who it is and how the server's ticks map to its time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Welcome {
    pub player: Player,
    /// How long a tick takes, in microseconds.
    pub tick_micros: u32,
    /// A tick the server ran, and its time when it ran it.
    pub tick: u64,
    pub tick_time: Time,
    /// The hello's time.
    pub sent: Time,
    /// The server's time when it answered.
    pub time: Time,
}

mod kind {
    pub const HELLO: u8 = 1;
    pub const WELCOME: u8 = 2;
    pub const REFUSED: u8 = 3;
    pub const INPUTS: u8 = 4;
    pub const ACK: u8 = 5;
    pub const SNAPSHOT: u8 = 6;
    pub const PING: u8 = 7;
    pub const PONG: u8 = 8;
    pub const RELIABLE: u8 = 9;
}

/// Whether [`Message::decode`] reads `bytes` as a [`Message::Snapshot`], which is worth only until
/// the next one. Bytes too short for its head are something else, and must all arrive. Only the
/// native socket sends snapshots: a browser is only a client.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn is_snapshot(bytes: &[u8]) -> bool {
    bytes.first() == Some(&kind::SNAPSHOT) && bytes.len() >= SNAPSHOT_HEAD
}

/// The kind and the count of inputs, before the delta.
#[cfg(not(target_arch = "wasm32"))]
const SNAPSHOT_HEAD: usize = 1 + 8;

impl Message {
    /// The bytes that [`Message::decode`] reads back.
    ///
    /// # Panics
    /// If an input is longer than [`MAX_INPUT`], or there are more than 65,535 inputs. The client
    /// refuses those before they get here.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![];
        match self {
            Message::Hello { version, sent } => {
                out.push(kind::HELLO);
                out.extend(MAGIC);
                out.extend(version.to_le_bytes());
                out.extend(sent.to_le_bytes());
            }
            Message::Welcome(w) => {
                out.push(kind::WELCOME);
                out.extend(w.player.0.to_le_bytes());
                out.extend(w.tick_micros.to_le_bytes());
                for n in [w.tick, w.tick_time, w.sent, w.time] {
                    out.extend(n.to_le_bytes());
                }
            }
            Message::Refused(refusal) => {
                out.push(kind::REFUSED);
                match refusal {
                    Refusal::Version { server } => {
                        out.push(0);
                        out.extend(server.to_le_bytes());
                    }
                    Refusal::Full => out.push(1),
                }
            }
            Message::Inputs { first, inputs } => {
                out.push(kind::INPUTS);
                out.extend(first.to_le_bytes());
                let count = u16::try_from(inputs.len()).expect("at most 65,535 inputs");
                out.extend(count.to_le_bytes());
                for input in inputs {
                    assert!(input.bytes.len() <= MAX_INPUT, "an input too long");
                    out.extend(input.tick.to_le_bytes());
                    let len = u16::try_from(input.bytes.len()).expect("at most MAX_INPUT");
                    out.extend(len.to_le_bytes());
                    out.extend(&input.bytes);
                }
            }
            Message::Ack { tick } => {
                out.push(kind::ACK);
                out.extend(tick.to_le_bytes());
            }
            Message::Snapshot { inputs, delta } => {
                out.push(kind::SNAPSHOT);
                out.extend(inputs.to_le_bytes());
                out.extend(delta);
            }
            Message::Ping { sent } => {
                out.push(kind::PING);
                out.extend(sent.to_le_bytes());
            }
            Message::Pong { sent, time } => {
                out.push(kind::PONG);
                out.extend(sent.to_le_bytes());
                out.extend(time.to_le_bytes());
            }
            Message::Reliable(bytes) => {
                out.push(kind::RELIABLE);
                out.extend(bytes);
            }
        }
        out
    }

    /// Reads a message.
    ///
    /// # Errors
    /// [`Error::Damaged`] if the bytes aren't a message.
    pub fn decode(bytes: &[u8]) -> Result<Message, Error> {
        let (&kind, rest) = bytes.split_first().ok_or(Error::Damaged("empty"))?;
        let mut r = Reader(rest);
        let message = match kind {
            kind::HELLO => {
                if r.take(4)? != MAGIC {
                    return Err(Error::Damaged("not a hello of Kepler"));
                }
                Message::Hello {
                    version: r.u32()?,
                    sent: r.u64()?,
                }
            }
            kind::WELCOME => Message::Welcome(Welcome {
                player: Player(r.u32()?),
                tick_micros: r.u32()?,
                tick: r.u64()?,
                tick_time: r.u64()?,
                sent: r.u64()?,
                time: r.u64()?,
            }),
            kind::REFUSED => Message::Refused(match r.u8()? {
                0 => Refusal::Version { server: r.u32()? },
                1 => Refusal::Full,
                _ => return Err(Error::Damaged("an unknown refusal")),
            }),
            kind::INPUTS => {
                let first = r.u64()?;
                let count = usize::from(r.u16()?);
                // Each input needs its head, so the bytes bound what is allocated.
                let mut inputs = Vec::with_capacity(count.min(r.0.len() / INPUT_HEAD));
                for _ in 0..count {
                    let tick = r.u64()?;
                    let len = usize::from(r.u16()?);
                    if len > MAX_INPUT {
                        return Err(Error::Damaged("an input too long"));
                    }
                    inputs.push(Input {
                        tick,
                        bytes: r.take(len)?.to_vec(),
                    });
                }
                first
                    .checked_add(inputs.len() as u64)
                    .ok_or(Error::Damaged("inputs past the last number"))?;
                Message::Inputs { first, inputs }
            }
            kind::ACK => Message::Ack { tick: r.u64()? },
            kind::SNAPSHOT => Message::Snapshot {
                inputs: r.u64()?,
                delta: r.rest().to_vec(),
            },
            kind::PING => Message::Ping { sent: r.u64()? },
            kind::PONG => Message::Pong {
                sent: r.u64()?,
                time: r.u64()?,
            },
            kind::RELIABLE => Message::Reliable(r.rest().to_vec()),
            _ => return Err(Error::Damaged("an unknown kind")),
        };
        if !r.0.is_empty() {
            return Err(Error::Damaged("bytes after the message"));
        }
        Ok(message)
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        if self.0.len() < n {
            return Err(Error::Damaged("too short"));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.0)
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().expect("2")))
    }

    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4")))
    }

    fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().expect("8")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exactly the bytes that decode as a snapshot are one.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_snapshot_is_what_decodes_as_one() {
        let snapshot = Message::Snapshot {
            inputs: 3,
            delta: vec![],
        }
        .encode();
        assert!(is_snapshot(&snapshot));
        assert!(matches!(
            Message::decode(&snapshot),
            Ok(Message::Snapshot { .. })
        ));
        let short = &snapshot[..SNAPSHOT_HEAD - 1];
        assert!(!is_snapshot(short));
        assert!(Message::decode(short).is_err());
        assert!(!is_snapshot(&[]));
        assert!(!is_snapshot(&Message::Reliable(vec![6; 20]).encode()));
    }

    fn all() -> Vec<Message> {
        vec![
            Message::Hello {
                version: 3,
                sent: 99,
            },
            Message::Welcome(Welcome {
                player: Player(2),
                tick_micros: 16_667,
                tick: 40,
                tick_time: 666_680,
                sent: 12,
                time: 670_000,
            }),
            Message::Refused(Refusal::Version { server: 4 }),
            Message::Refused(Refusal::Full),
            Message::Inputs {
                first: 7,
                inputs: vec![
                    Input {
                        tick: 50,
                        bytes: b"fire".to_vec(),
                    },
                    Input {
                        tick: 51,
                        bytes: vec![],
                    },
                ],
            },
            Message::Inputs {
                first: 0,
                inputs: vec![],
            },
            Message::Ack { tick: 1 << 40 },
            Message::Snapshot {
                inputs: 9,
                delta: vec![1, 2, 3],
            },
            Message::Ping { sent: 5 },
            Message::Pong { sent: 5, time: 6 },
            Message::Reliable(b"gg".to_vec()),
            Message::Reliable(vec![]),
        ]
    }

    #[test]
    fn every_message_reads_back() {
        for message in all() {
            let bytes = message.encode();
            assert_eq!(Message::decode(&bytes), Ok(message));
        }
    }

    #[test]
    fn the_head_of_inputs_is_what_encode_writes() {
        let empty = Message::Inputs {
            first: 0,
            inputs: vec![],
        };
        assert_eq!(empty.encode().len(), INPUTS_HEAD);
        let one = Message::Inputs {
            first: 0,
            inputs: vec![Input {
                tick: 0,
                bytes: vec![],
            }],
        };
        assert_eq!(one.encode().len(), INPUTS_HEAD + INPUT_HEAD);
    }

    /// Every message cut short is refused, and so is every one with a byte more, except where the
    /// last field is the rest of the bytes: there only a cut head is refused.
    #[test]
    fn a_cut_or_a_longer_message_is_refused() {
        for message in all() {
            let bytes = message.encode();
            let head = match message {
                Message::Snapshot { .. } => 9,
                Message::Reliable(_) => 1,
                _ => bytes.len(),
            };
            for len in 0..head {
                assert!(
                    Message::decode(&bytes[..len]).is_err(),
                    "{message:?} cut to {len}"
                );
            }
            let mut longer = bytes.clone();
            longer.push(0);
            let open = matches!(message, Message::Snapshot { .. } | Message::Reliable(_));
            assert_eq!(Message::decode(&longer).is_err(), !open, "{message:?}");
        }
    }

    #[test]
    fn damage_is_named() {
        let damaged = |bytes: &[u8]| match Message::decode(bytes) {
            Err(Error::Damaged(why)) => why,
            other => panic!("{other:?}"),
        };
        assert_eq!(damaged(&[]), "empty");
        assert_eq!(damaged(&[0]), "an unknown kind");
        assert_eq!(damaged(&[kind::REFUSED, 2]), "an unknown refusal");
        let mut hello = Message::Hello {
            version: 1,
            sent: 0,
        }
        .encode();
        hello[1] = b'X';
        assert_eq!(damaged(&hello), "not a hello of Kepler");

        let mut long = vec![kind::INPUTS];
        long.extend(0u64.to_le_bytes());
        long.extend(1u16.to_le_bytes());
        long.extend(0u64.to_le_bytes());
        long.extend((MAX_INPUT as u16 + 1).to_le_bytes());
        long.extend(vec![0; MAX_INPUT + 1]);
        assert_eq!(damaged(&long), "an input too long");

        let mut past = vec![kind::INPUTS];
        past.extend(u64::MAX.to_le_bytes());
        past.extend(1u16.to_le_bytes());
        past.extend(0u64.to_le_bytes());
        past.extend(0u16.to_le_bytes());
        assert_eq!(damaged(&past), "inputs past the last number");
    }

    /// A count of inputs that the bytes can't hold allocates nothing large.
    #[test]
    fn a_large_count_of_inputs_with_few_bytes_is_refused() {
        let mut bytes = vec![kind::INPUTS];
        bytes.extend(0u64.to_le_bytes());
        bytes.extend(u16::MAX.to_le_bytes());
        assert_eq!(Message::decode(&bytes), Err(Error::Damaged("too short")));
    }

    #[test]
    #[should_panic(expected = "an input too long")]
    fn encode_refuses_an_input_too_long() {
        let _ = Message::Inputs {
            first: 0,
            inputs: vec![Input {
                tick: 0,
                bytes: vec![0; MAX_INPUT + 1],
            }],
        }
        .encode();
    }
}
