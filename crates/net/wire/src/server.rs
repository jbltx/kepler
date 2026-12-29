//! The server's side: who joined, what each player acknowledged, and which inputs it has.
//!
//! The server trusts nothing that arrives. Damaged and unexpected messages are dropped and
//! reported, so that the game can close a connection that sends too many.

use crate::message::{Input, Message, Refusal, Welcome};
use crate::{Channel, Error, Player, Time, Transport, VERSION, send};
use kepler_delta::Encoder;
use std::collections::BTreeMap;

/// What a player's messages meant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The player joined, and got its welcome.
    Joined,
    /// The player was refused, and told why. Close its connection.
    Refused(Refusal),
    /// An input for a tick. Each comes once, in the order the client made them.
    Input(Input),
    /// Something for the game that the player sent reliably.
    Reliable(Vec<u8>),
    /// A message that was dropped, or an answer that couldn't go, and why.
    Dropped(Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Connected, no hello yet.
    Connected,
    Joined,
    Refused,
}

#[derive(Clone, Debug)]
struct Peer {
    state: State,
    /// The newest snapshot it kept.
    acked: Option<u64>,
    /// How many of its inputs arrived, which is the number of the next one.
    inputs: u64,
}

/// The server's side of every connection.
#[derive(Clone, Debug)]
pub struct Server {
    tick_micros: u32,
    most_players: usize,
    peers: BTreeMap<Player, Peer>,
    next: u32,
    /// The last tick that ran, and the server's time when it did.
    tick: u64,
    tick_time: Time,
}

impl Server {
    /// A server whose ticks take `tick_micros` microseconds, for at most `most_players` players.
    #[must_use]
    pub fn new(tick_micros: u32, most_players: usize) -> Self {
        Server {
            tick_micros: tick_micros.max(1),
            most_players,
            peers: BTreeMap::new(),
            next: 0,
            tick: 0,
            tick_time: 0,
        }
    }

    /// A new connection, before its hello.
    ///
    /// # Panics
    /// After 2^32 connections.
    pub fn connect(&mut self) -> Player {
        let player = Player(self.next);
        self.next = self
            .next
            .checked_add(1)
            .expect("fewer than 2^32 connections");
        self.peers.insert(
            player,
            Peer {
                state: State::Connected,
                acked: None,
                inputs: 0,
            },
        );
        player
    }

    /// Forgets a connection that closed.
    pub fn disconnect(&mut self, player: Player) {
        self.peers.remove(&player);
    }

    /// Says that tick `tick` ran at `time`, which the welcome tells new clients.
    pub fn ticked(&mut self, tick: u64, time: Time) {
        self.tick = tick;
        self.tick_time = time;
    }

    /// The players that joined.
    pub fn players(&self) -> impl Iterator<Item = Player> + '_ {
        self.peers
            .iter()
            .filter(|(_, peer)| peer.state == State::Joined)
            .map(|(player, _)| *player)
    }

    /// The newest snapshot that the player kept.
    #[must_use]
    pub fn acked(&self, player: Player) -> Option<u64> {
        self.peers.get(&player).and_then(|peer| peer.acked)
    }

    /// Reads what arrived from a player and answers hellos and pings. An answer that can't go is an
    /// [`Event::Dropped`] with [`Error::Send`], among the other events; after a hello the peer then
    /// stays unjoined.
    ///
    /// # Errors
    /// [`Error::NoPlayer`] if the player isn't connected.
    pub fn receive(
        &mut self,
        player: Player,
        transport: &mut impl Transport,
        now: Time,
    ) -> Result<Vec<Event>, Error> {
        let joined = self.players().count();
        let welcome = Welcome {
            player,
            tick_micros: self.tick_micros,
            tick: self.tick,
            tick_time: self.tick_time,
            sent: 0,
            time: now,
        };
        let full = joined >= self.most_players;
        let peer = self.peers.get_mut(&player).ok_or(Error::NoPlayer(player))?;
        let mut events = vec![];
        while let Some(received) = transport.receive() {
            if peer.state == State::Refused {
                continue;
            }
            let message = match Message::decode(&received.bytes) {
                Ok(message) => message,
                Err(e) => {
                    events.push(Event::Dropped(e));
                    continue;
                }
            };
            match (peer.state, message) {
                (State::Connected, Message::Hello { version, sent }) => {
                    let refusal = if version != VERSION {
                        Some(Refusal::Version { server: VERSION })
                    } else if full {
                        Some(Refusal::Full)
                    } else {
                        None
                    };
                    let (answer, state, event) = match refusal {
                        Some(refusal) => (
                            Message::Refused(refusal),
                            State::Refused,
                            Event::Refused(refusal),
                        ),
                        None => (
                            Message::Welcome(Welcome { sent, ..welcome }),
                            State::Joined,
                            Event::Joined,
                        ),
                    };
                    // Only an answer that went counts: until then the peer takes no slot, and
                    // another hello may join.
                    match send(transport, Channel::Ordered, &answer) {
                        Ok(()) => {
                            peer.state = state;
                            events.push(event);
                        }
                        Err(e) => events.push(Event::Dropped(e)),
                    }
                }
                (State::Connected, _) => {
                    events.push(Event::Dropped(Error::Unexpected(
                        "a message before a hello",
                    )));
                }
                (State::Joined, Message::Inputs { first, inputs }) => {
                    // Earlier ones arrived already. A gap means a later datagram overtook the
                    // one with the missing inputs, which a later one sends again.
                    if first > peer.inputs {
                        continue;
                    }
                    let skip = usize::try_from(peer.inputs - first).unwrap_or(usize::MAX);
                    for input in inputs.into_iter().skip(skip) {
                        peer.inputs += 1;
                        events.push(Event::Input(input));
                    }
                }
                (State::Joined, Message::Ack { tick }) => {
                    peer.acked = peer.acked.max(Some(tick));
                }
                (State::Joined, Message::Ping { sent }) => {
                    // An error here must not lose the inputs read before it.
                    let pong = Message::Pong { sent, time: now };
                    if let Err(e) = send(transport, Channel::Datagram, &pong) {
                        events.push(Event::Dropped(e));
                    }
                }
                (State::Joined, Message::Reliable(bytes)) => events.push(Event::Reliable(bytes)),
                (State::Joined, Message::Hello { .. }) => {
                    events.push(Event::Dropped(Error::Unexpected("a second hello")));
                }
                (State::Joined, _) => {
                    events.push(Event::Dropped(Error::Unexpected(
                        "a message that only a server sends",
                    )));
                }
                (State::Refused, _) => unreachable!("skipped above"),
            }
        }
        Ok(events)
    }

    /// Sends a player the encoder's newest snapshot, as a delta against the newest one the player
    /// kept, and tells it how many of its inputs arrived.
    ///
    /// # Errors
    /// [`Error::NotJoined`] if the player hasn't joined, [`Error::NoPlayer`] if it isn't
    /// connected, [`Error::Send`] if the transport refuses.
    pub fn send_snapshot(
        &self,
        player: Player,
        transport: &mut impl Transport,
        encoder: &Encoder,
    ) -> Result<(), Error> {
        let peer = self.joined(player)?;
        let message = Message::Snapshot {
            inputs: peer.inputs,
            delta: encoder.encode(peer.acked),
        };
        send(transport, Channel::Datagram, &message)
    }

    /// Sends a player something for the game that must arrive.
    ///
    /// # Errors
    /// As [`Server::send_snapshot`].
    pub fn send_reliable(
        &self,
        player: Player,
        transport: &mut impl Transport,
        bytes: Vec<u8>,
    ) -> Result<(), Error> {
        self.joined(player)?;
        send(transport, Channel::Message, &Message::Reliable(bytes))
    }

    fn joined(&self, player: Player) -> Result<&Peer, Error> {
        let peer = self.peers.get(&player).ok_or(Error::NoPlayer(player))?;
        if peer.state != State::Joined {
            return Err(Error::NotJoined);
        }
        Ok(peer)
    }
}
