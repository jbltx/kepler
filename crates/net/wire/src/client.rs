//! The client's side: joining, the inputs the server hasn't acknowledged yet, the snapshots it
//! kept, and the server's clock.

use crate::clock::Clock;
use crate::message::{INPUT_HEAD, INPUTS_HEAD, Input, MAX_INPUT, Message, Refusal, Welcome};
use crate::{Channel, Error, Time, Transport, VERSION, send};
use kepler_delta::{Decoder, Rebuilt};
use std::collections::VecDeque;

/// How many inputs the client keeps while the server acknowledges none. At 60 ticks a second and a
/// few inputs a tick, that is seconds of silence.
const MOST_PENDING: usize = 256;

/// How often the client pings, in microseconds, so that the clock follows the server's.
const PING_EVERY: Time = 250_000;

/// How many reliable messages the client holds while it waits for the welcome. Each goes on a
/// stream of its own, so one the server sent just after the welcome can arrive before it.
const MOST_EARLY: usize = 64;

/// What the server's messages meant.
pub enum ClientEvent {
    /// The server took the client.
    Welcome(Welcome),
    /// The server refused the client.
    Refused(Refusal),
    /// A snapshot newer than every one kept. Load it, then [`keep`](Client::keep) it.
    Snapshot(Rebuilt),
    /// Something for the game that the server sent reliably.
    Reliable(Vec<u8>),
    /// A message that was dropped, and why.
    Dropped(Error),
}

#[derive(Debug)]
enum State {
    Idle,
    /// The hello went, no answer yet.
    Joining,
    Joined {
        welcome: Welcome,
        clock: Clock,
    },
    Refused(Refusal),
}

/// The client's side of its connection.
pub struct Client {
    state: State,
    decoder: Decoder,
    newest: Option<u64>,
    /// Inputs the server hasn't acknowledged, the first numbered `first`.
    pending: VecDeque<Input>,
    first: u64,
    last_ping: Option<Time>,
    /// Reliable messages that arrived before the welcome, in the order they arrived.
    early: Vec<Vec<u8>>,
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Client {
    #[must_use]
    pub fn new() -> Self {
        Client {
            state: State::Idle,
            decoder: Decoder::new(),
            newest: None,
            pending: VecDeque::new(),
            first: 0,
            last_ping: None,
            early: vec![],
        }
    }

    /// Says hello. The answer comes through [`receive`](Client::receive).
    ///
    /// # Errors
    /// [`Error::Send`] if the transport refuses.
    pub fn join(&mut self, transport: &mut impl Transport, now: Time) -> Result<(), Error> {
        let hello = Message::Hello {
            version: VERSION,
            sent: now,
        };
        send(transport, Channel::Ordered, &hello)?;
        self.state = State::Joining;
        Ok(())
    }

    /// The welcome, once the client joined.
    #[must_use]
    pub fn welcome(&self) -> Option<&Welcome> {
        match &self.state {
            State::Joined { welcome, .. } => Some(welcome),
            _ => None,
        }
    }

    /// Why the server refused the client, if it did.
    #[must_use]
    pub fn refusal(&self) -> Option<Refusal> {
        match self.state {
            State::Refused(refusal) => Some(refusal),
            _ => None,
        }
    }

    /// The server's clock, once the client joined.
    #[must_use]
    pub fn clock(&self) -> Option<&Clock> {
        match &self.state {
            State::Joined { clock, .. } => Some(clock),
            _ => None,
        }
    }

    /// The newest snapshot the client kept.
    #[must_use]
    pub fn newest(&self) -> Option<u64> {
        self.newest
    }

    /// How many inputs wait for the server's acknowledgement.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// An input for the server's tick `tick`, which [`send`](Client::send) sends until the server
    /// has it.
    ///
    /// # Errors
    /// [`Error::InputTooLong`] if it has more than [`MAX_INPUT`] bytes,
    /// [`Error::TooManyInputs`] if the server acknowledged none of the last ones.
    pub fn input(&mut self, tick: u64, bytes: Vec<u8>) -> Result<(), Error> {
        if bytes.len() > MAX_INPUT {
            return Err(Error::InputTooLong { len: bytes.len() });
        }
        if self.pending.len() >= MOST_PENDING {
            return Err(Error::TooManyInputs { most: MOST_PENDING });
        }
        self.pending.push_back(Input { tick, bytes });
        Ok(())
    }

    /// Sends the inputs the server doesn't have, as many as fit one datagram from the oldest on,
    /// and a ping now and then.
    ///
    /// # Errors
    /// [`Error::NotJoined`] before the welcome, [`Error::Send`] if the transport refuses.
    pub fn send(&mut self, transport: &mut impl Transport, now: Time) -> Result<(), Error> {
        if !matches!(self.state, State::Joined { .. }) {
            return Err(Error::NotJoined);
        }
        if self
            .last_ping
            .is_none_or(|at| now.saturating_sub(at) >= PING_EVERY)
        {
            send(transport, Channel::Datagram, &Message::Ping { sent: now })?;
            self.last_ping = Some(now);
        }
        if self.pending.is_empty() {
            return Ok(());
        }
        let mut room = transport.max_datagram().saturating_sub(INPUTS_HEAD);
        let mut inputs = vec![];
        for input in &self.pending {
            let cost = INPUT_HEAD + input.bytes.len();
            // One input always goes: `send` turns a datagram too large into a message.
            if cost > room && !inputs.is_empty() {
                break;
            }
            room = room.saturating_sub(cost);
            inputs.push(input.clone());
        }
        let message = Message::Inputs {
            first: self.first,
            inputs,
        };
        send(transport, Channel::Datagram, &message)
    }

    /// Sends the server something for the game that must arrive.
    ///
    /// # Errors
    /// [`Error::NotJoined`] before the welcome, [`Error::Send`] if the transport refuses.
    pub fn send_reliable(
        &mut self,
        transport: &mut impl Transport,
        bytes: Vec<u8>,
    ) -> Result<(), Error> {
        if !matches!(self.state, State::Joined { .. }) {
            return Err(Error::NotJoined);
        }
        send(transport, Channel::Message, &Message::Reliable(bytes))
    }

    /// Reads what arrived from the server. Snapshots that are no newer than the newest kept are
    /// dropped without a word: they came late or twice. So are snapshots that come before the
    /// welcome. Reliable messages that come before the welcome follow it.
    pub fn receive(&mut self, transport: &mut impl Transport, now: Time) -> Vec<ClientEvent> {
        let mut events = vec![];
        while let Some(received) = transport.receive() {
            let message = match Message::decode(&received.bytes) {
                Ok(message) => message,
                Err(e) => {
                    events.push(ClientEvent::Dropped(e));
                    continue;
                }
            };
            match (&mut self.state, message) {
                (State::Joining, Message::Welcome(welcome)) => {
                    let Some(clock) = Clock::new(&welcome, now) else {
                        events.push(ClientEvent::Dropped(Error::Unexpected(
                            "a welcome to a hello sent after now",
                        )));
                        continue;
                    };
                    self.state = State::Joined { welcome, clock };
                    events.push(ClientEvent::Welcome(welcome));
                    events.extend(self.early.drain(..).map(ClientEvent::Reliable));
                }
                (State::Joining, Message::Refused(refusal)) => {
                    self.state = State::Refused(refusal);
                    self.early.clear();
                    events.push(ClientEvent::Refused(refusal));
                }
                // A datagram that overtook the welcome, as it may on a real network. The server
                // sends a newer one.
                (State::Joining, Message::Snapshot { .. }) => {}
                (State::Joining, Message::Reliable(bytes)) => {
                    if self.early.len() < MOST_EARLY {
                        self.early.push(bytes);
                    } else {
                        events.push(ClientEvent::Dropped(Error::Unexpected(
                            "too many reliable messages before the welcome",
                        )));
                    }
                }
                (State::Joined { .. }, Message::Snapshot { inputs, delta }) => {
                    self.acknowledged(inputs);
                    match self.decoder.decode(&delta) {
                        Ok(rebuilt) if Some(rebuilt.tick()) <= self.newest => {}
                        Ok(rebuilt) => events.push(ClientEvent::Snapshot(rebuilt)),
                        Err(e) => events.push(ClientEvent::Dropped(e.into())),
                    }
                }
                (State::Joined { clock, .. }, Message::Pong { sent, time }) => {
                    clock.sample(sent, time, now);
                }
                (State::Joined { .. }, Message::Reliable(bytes)) => {
                    events.push(ClientEvent::Reliable(bytes));
                }
                _ => events.push(ClientEvent::Dropped(Error::Unexpected(
                    "a message the client doesn't expect now",
                ))),
            }
        }
        events
    }

    /// The server has the first `inputs` inputs: forget those.
    fn acknowledged(&mut self, inputs: u64) {
        while self.first < inputs && self.pending.pop_front().is_some() {
            self.first += 1;
        }
    }

    /// Keeps a snapshot that the world loaded, and acknowledges it, so that the server sends
    /// deltas against it.
    ///
    /// # Errors
    /// [`Error::Send`] if the transport refuses.
    pub fn keep(&mut self, transport: &mut impl Transport, rebuilt: Rebuilt) -> Result<u64, Error> {
        let tick = self.decoder.keep(rebuilt);
        self.newest = self.newest.max(Some(tick));
        send(transport, Channel::Datagram, &Message::Ack { tick })?;
        Ok(tick)
    }
}
