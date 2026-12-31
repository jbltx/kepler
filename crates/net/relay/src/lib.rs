//! A relay that forwards packets between peers that can't reach each other, such as two players
//! behind home routers. It never sees game state: it reads a room id and a peer id in a header of
//! five bytes or fewer, and forwards the rest as opaque bytes, unchanged.
//!
//! Each peer has one connection to the relay, any [`Transport`]: a WebTransport socket of
//! `kepler-wire` in `kepler relay serve`, an in-memory one in tests. It joins a room with an id of
//! its own choosing, then sends to one peer of the room or to all of them. Datagrams stay
//! datagrams and reliable messages stay reliable: the relay forwards each on the channel it came
//! on. Ordered messages from one peer arrive in the order that peer sent them.
//!
//! ```text
//! peer → relay   Join     on the ordered channel: J, room u64, peer u32
//! relay → peer   Welcome  on the ordered channel: W
//!                Refused  on the ordered channel: R, why u8
//! peer → relay   Data     on any channel: D, to u32 (ALL for every other peer), payload
//! relay → peer   Data     on the same channel: D, from u32, the same payload
//! ```
//!
//! Numbers are little-endian. [`Relay`] does no I/O and reads no clock: the caller hands it each
//! connection and the time. [`Peer`] wraps a peer's connection and is a [`Transport`] itself, so
//! `kepler-wire`'s client and server can talk through the relay as they do through a socket.
//!
//! Reliable data that arrives before the join, such as a message on a stream of its own that
//! overtook the join, waits for it: up to [`Limits::burst`] bytes, and at least one message. The
//! relay forwards it once the peer joined, and drops it if the join is refused.
//!
//! Limits: at most [`Limits::rooms`] rooms and [`Limits::peers_per_room`] peers in each. Each peer
//! has a budget of bytes that the relay sends for it, each copy counted, which fills at
//! [`Limits::bytes_per_second`] up to [`Limits::burst`]. A peer whose budget ran out isn't read
//! until it fills again. Nothing it sent is dropped for it: what waits holds the peer back, as
//! QUIC does when a receiver is slow. So one peer can't flood the others.
//!
//! A receiver that doesn't read holds the relay's memory instead: [`Relay::let_go_slow`] lets go
//! each one that the relay owes more than [`Limits::backlog`] bytes. At most [`Limits::pending`]
//! connections wait for a seat in a room, and each for at most [`Limits::join_within`]: one that
//! hasn't joined by then, or was refused, is let go.

use std::collections::BTreeMap;
use std::fmt;

pub use kepler_netsim::{Channel, Received, SendError, Transport};

/// A room, which the peers agree on, for example through a lobby.
pub type Room = u64;
/// A peer in a room, which the peer chooses.
pub type PeerId = u32;
/// Microseconds, on the clock of the caller.
pub type Time = u64;

/// Sends to every other peer of the room. No peer may have this id.
pub const ALL: PeerId = PeerId::MAX;
/// The bytes before the payload of each forwarded message.
pub const HEADER: usize = 5;

const JOIN: u8 = b'J';
const WELCOME: u8 = b'W';
const REFUSED: u8 = b'R';
const DATA: u8 = b'D';
const JOIN_LEN: usize = 1 + 8 + 4;
/// How many messages one connection may hand over in one [`Relay::pump`], so that the others
/// get their turn.
const PER_PUMP: usize = 64;
const MICROS: i128 = 1_000_000;

/// Why the relay refused a join.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Another peer of the room has this id.
    Taken,
    /// The room has [`Limits::peers_per_room`] peers.
    RoomFull,
    /// The relay has [`Limits::rooms`] rooms.
    Full,
    /// The id is [`ALL`].
    Reserved,
}

impl Refusal {
    fn code(self) -> u8 {
        match self {
            Refusal::Taken => 1,
            Refusal::RoomFull => 2,
            Refusal::Full => 3,
            Refusal::Reserved => 4,
        }
    }

    fn from_code(code: u8) -> Option<Refusal> {
        match code {
            1 => Some(Refusal::Taken),
            2 => Some(Refusal::RoomFull),
            3 => Some(Refusal::Full),
            4 => Some(Refusal::Reserved),
            _ => None,
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refusal::Taken => "another peer of the room has this id",
            Refusal::RoomFull => "the room is full",
            Refusal::Full => "the relay has no room for another room",
            Refusal::Reserved => "the id is reserved for sending to all",
        })
    }
}

impl std::error::Error for Refusal {}

/// How much the relay allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub rooms: usize,
    pub peers_per_room: usize,
    /// How fast the budget of each peer fills, in bytes that the relay sends for it.
    pub bytes_per_second: u64,
    /// The most a budget holds, and what it starts with.
    pub burst: u64,
    /// The most bytes the relay may owe one receiver, sent but not yet taken by it.
    pub backlog: usize,
    /// The most connections that have no seat in a room yet.
    pub pending: usize,
    /// How long a connection may go without a seat in a room, in microseconds.
    pub join_within: Time,
}

impl Limits {
    /// 1024 rooms of 16 peers, each peer 1 MiB a second with bursts of 256 KiB. A receiver may
    /// fall 4 MiB behind. 256 connections may wait 10 seconds for a seat.
    pub const DEFAULT: Limits = Limits {
        rooms: 1024,
        peers_per_room: 16,
        bytes_per_second: 1 << 20,
        burst: 256 << 10,
        backlog: 4 << 20,
        pending: 256,
        join_within: 10_000_000,
    };
}

impl Default for Limits {
    fn default() -> Self {
        Limits::DEFAULT
    }
}

/// A connection that the relay holds, numbered by the relay from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Link(pub u64);

/// What the relay did, counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Copies sent to peers.
    pub forwarded: u64,
    /// Data from a peer that hasn't joined, to nobody, or a datagram too large for a receiver.
    /// Reliable data that waited for a join that was refused, or that didn't fit while it waited.
    pub dropped: u64,
    /// Joins refused.
    pub refused: u64,
    /// Messages that are neither a join nor data, or a join on the wrong channel or a second time.
    pub damaged: u64,
    /// Connections let go because they hadn't joined in time, or fell too far behind.
    pub let_go: u64,
}

struct Slot<T> {
    transport: T,
    seat: Option<(Room, PeerId)>,
    /// Bytes times a million, so that it fills without losing fractions. Below 0 is a debt.
    budget: i128,
    filled: Time,
    /// When the relay took the connection.
    added: Time,
    /// Reliable data that arrived before the join, in order.
    held: Vec<Received>,
    held_bytes: usize,
}

/// The relay: rooms of peers, each on a connection. See the crate's documentation.
pub struct Relay<T> {
    limits: Limits,
    next: u64,
    links: BTreeMap<Link, Slot<T>>,
    rooms: BTreeMap<Room, BTreeMap<PeerId, Link>>,
    stats: Stats,
}

impl<T: Transport> Relay<T> {
    pub fn new(limits: Limits) -> Self {
        Relay {
            limits,
            next: 0,
            links: BTreeMap::new(),
            rooms: BTreeMap::new(),
            stats: Stats::default(),
        }
    }

    /// Takes a new connection, which still has to join a room. None, and the connection dropped,
    /// if [`Limits::pending`] connections already wait for a seat.
    pub fn add(&mut self, transport: T, now: Time) -> Option<Link> {
        if self.pending() >= self.limits.pending {
            self.stats.let_go += 1;
            return None;
        }
        let link = Link(self.next);
        self.next += 1;
        self.links.insert(
            link,
            Slot {
                transport,
                seat: None,
                budget: i128::from(self.limits.burst) * MICROS,
                filled: now,
                added: now,
                held: vec![],
                held_bytes: 0,
            },
        );
        Some(link)
    }

    /// The connections that have no seat in a room.
    pub fn pending(&self) -> usize {
        self.links
            .values()
            .filter(|slot| slot.seat.is_none())
            .count()
    }

    /// Lets go each receiver that `unsent` says the relay owes more than [`Limits::backlog`]
    /// bytes: one that stopped reading but stays connected. It answers how many.
    pub fn let_go_slow(&mut self, mut unsent: impl FnMut(&T) -> usize) -> usize {
        let backlog = self.limits.backlog;
        let before = self.links.len();
        self.retain(|transport| unsent(transport) <= backlog);
        let gone = before - self.links.len();
        self.stats.let_go += gone as u64;
        gone
    }

    /// Lets a connection go, and its peer leave its room.
    pub fn remove(&mut self, link: Link) -> Option<T> {
        let slot = self.links.remove(&link)?;
        if let Some((room, peer)) = slot.seat
            && let Some(peers) = self.rooms.get_mut(&room)
        {
            peers.remove(&peer);
            if peers.is_empty() {
                self.rooms.remove(&room);
            }
        }
        Some(slot.transport)
    }

    /// Lets go each connection for which `keep` says false, such as those that closed.
    pub fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
        let gone: Vec<Link> = self
            .links
            .iter()
            .filter(|(_, slot)| !keep(&slot.transport))
            .map(|(link, _)| *link)
            .collect();
        for link in gone {
            self.remove(link);
        }
    }

    pub fn connections(&self) -> usize {
        self.links.len()
    }

    /// The peers of a room, in the order of their ids.
    pub fn peers(&self, room: Room) -> Vec<PeerId> {
        self.rooms
            .get(&room)
            .map(|peers| peers.keys().copied().collect())
            .unwrap_or_default()
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Reads what each connection sent and forwards it. Lets go those that waited too long for a
    /// seat.
    pub fn pump(&mut self, now: Time) {
        let within = self.limits.join_within;
        let late: Vec<Link> = self
            .links
            .iter()
            .filter(|(_, slot)| slot.seat.is_none() && now.saturating_sub(slot.added) > within)
            .map(|(link, _)| *link)
            .collect();
        for link in late {
            self.remove(link);
            self.stats.let_go += 1;
        }
        let links: Vec<Link> = self.links.keys().copied().collect();
        for link in links {
            for _ in 0..PER_PUMP {
                let Some(slot) = self.links.get_mut(&link) else {
                    break;
                };
                let rate = i128::from(self.limits.bytes_per_second);
                let elapsed = i128::from(now.saturating_sub(slot.filled));
                let most = i128::from(self.limits.burst) * MICROS;
                slot.budget = most.min(slot.budget.saturating_add(elapsed * rate));
                slot.filled = slot.filled.max(now);
                if slot.budget < 0 {
                    break;
                }
                let Some(received) = slot.transport.receive() else {
                    break;
                };
                self.handle(link, received);
            }
        }
    }

    fn handle(&mut self, from: Link, received: Received) {
        let Received { channel, bytes } = received;
        let Some(slot) = self.links.get(&from) else {
            return;
        };
        match (bytes.first(), slot.seat) {
            (Some(&JOIN), None) if channel == Channel::Ordered && bytes.len() == JOIN_LEN => {
                let mut room = [0; 8];
                room.copy_from_slice(&bytes[1..9]);
                let mut peer = [0; 4];
                peer.copy_from_slice(&bytes[9..13]);
                self.join(from, Room::from_le_bytes(room), PeerId::from_le_bytes(peer));
            }
            (Some(&DATA), Some((room, me))) if bytes.len() >= HEADER => {
                self.forward(from, room, me, Received { channel, bytes });
            }
            (Some(&DATA), None) if channel != Channel::Datagram && bytes.len() >= HEADER => {
                let limit = usize::try_from(self.limits.burst).unwrap_or(usize::MAX);
                let Some(slot) = self.links.get_mut(&from) else {
                    return;
                };
                if slot.held.is_empty() || slot.held_bytes + bytes.len() <= limit {
                    slot.held_bytes += bytes.len();
                    slot.held.push(Received { channel, bytes });
                } else {
                    self.stats.dropped += 1;
                }
            }
            (Some(&DATA), None) => self.stats.dropped += 1,
            _ => self.stats.damaged += 1,
        }
    }

    fn forward(&mut self, from: Link, room: Room, me: PeerId, received: Received) {
        let Received { channel, mut bytes } = received;
        let mut to = [0; 4];
        to.copy_from_slice(&bytes[1..HEADER]);
        let to = PeerId::from_le_bytes(to);
        let receivers: Vec<Link> = match self.rooms.get(&room) {
            Some(peers) if to == ALL => peers
                .iter()
                .filter(|(peer, _)| **peer != me)
                .map(|(_, link)| *link)
                .collect(),
            Some(peers) => peers.get(&to).copied().into_iter().collect(),
            None => vec![],
        };
        if receivers.is_empty() {
            self.stats.dropped += 1;
            return;
        }
        // Only the header changes: the receiver learns who sent it.
        bytes[1..HEADER].copy_from_slice(&me.to_le_bytes());
        let cost = (bytes.len() as i128) * (receivers.len() as i128) * MICROS;
        if let Some(slot) = self.links.get_mut(&from) {
            slot.budget -= cost;
        }
        for link in receivers {
            let Some(slot) = self.links.get_mut(&link) else {
                continue;
            };
            match slot.transport.send(channel, bytes.clone()) {
                Ok(()) => self.stats.forwarded += 1,
                Err(SendError::TooLarge { .. }) => self.stats.dropped += 1,
            }
        }
    }

    fn join(&mut self, link: Link, room: Room, peer: PeerId) {
        let refusal = if peer == ALL {
            Some(Refusal::Reserved)
        } else {
            match self.rooms.get(&room) {
                Some(peers) if peers.contains_key(&peer) => Some(Refusal::Taken),
                Some(peers) if peers.len() >= self.limits.peers_per_room => Some(Refusal::RoomFull),
                Some(_) => None,
                None if self.rooms.len() >= self.limits.rooms => Some(Refusal::Full),
                None if self.limits.peers_per_room == 0 => Some(Refusal::RoomFull),
                None => None,
            }
        };
        let Some(slot) = self.links.get_mut(&link) else {
            return;
        };
        let held = std::mem::take(&mut slot.held);
        slot.held_bytes = 0;
        let answer = match refusal {
            Some(refusal) => {
                self.stats.refused += 1;
                self.stats.dropped += held.len() as u64;
                vec![REFUSED, refusal.code()]
            }
            None => {
                slot.seat = Some((room, peer));
                self.rooms.entry(room).or_default().insert(peer, link);
                vec![WELCOME]
            }
        };
        // An answer of two bytes on a reliable channel always fits.
        let _ = slot.transport.send(Channel::Ordered, answer);
        if refusal.is_none() {
            for received in held {
                self.forward(link, room, peer, received);
            }
        }
    }
}

/// Where a peer stands with the relay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// It asked to join and waits for the answer.
    Joining,
    Joined,
    Refused(Refusal),
}

/// A peer's connection to the relay, which joins a room and then sends to the other peers.
///
/// It is a [`Transport`]: [`send`](Transport::send) goes to the peer that
/// [`talk_to`](Peer::talk_to) chose, [`ALL`] at first, and [`receive`](Transport::receive)
/// gives what any peer sent. [`receive_from`](Peer::receive_from) also says who sent it.
/// Datagrams sent before the relay welcomed the peer are dropped by the relay. Messages aren't:
/// the relay holds those that overtake the join, and forwards them after it.
///
/// Over the sockets of `kepler-wire`, a peer is a client of the relay, so a reliable send carries
/// at most 64 KiB, header included.
pub struct Peer<T> {
    inner: T,
    status: Status,
    to: PeerId,
}

impl<T: Transport> Peer<T> {
    /// Asks the relay to join `room` as `me`.
    pub fn join(mut inner: T, room: Room, me: PeerId) -> Result<Self, SendError> {
        let mut join = Vec::with_capacity(JOIN_LEN);
        join.push(JOIN);
        join.extend_from_slice(&room.to_le_bytes());
        join.extend_from_slice(&me.to_le_bytes());
        inner.send(Channel::Ordered, join)?;
        Ok(Peer {
            inner,
            status: Status::Joining,
            to: ALL,
        })
    }

    /// Changes only once something is received.
    pub fn status(&self) -> Status {
        self.status
    }

    /// Where [`Transport::send`] sends: a peer, or [`ALL`].
    pub fn talk_to(&mut self, to: PeerId) {
        self.to = to;
    }

    pub fn get_ref(&self) -> &T {
        &self.inner
    }

    pub fn get_mut(&mut self) -> &mut T {
        &mut self.inner
    }

    pub fn into_inner(self) -> T {
        self.inner
    }

    /// Sends `bytes` to one peer of the room, or to [`ALL`] of the others.
    pub fn send_to(
        &mut self,
        to: PeerId,
        channel: Channel,
        bytes: Vec<u8>,
    ) -> Result<(), SendError> {
        let max = self.max_datagram();
        if channel == Channel::Datagram && bytes.len() > max {
            return Err(SendError::TooLarge {
                len: bytes.len(),
                max,
            });
        }
        self.inner.send(channel, frame(to, &bytes))
    }

    /// What another peer sent, and who it is.
    pub fn receive_from(&mut self) -> Option<(PeerId, Received)> {
        loop {
            let Received { channel, bytes } = self.inner.receive()?;
            match bytes.as_slice() {
                [DATA, a, b, c, d, ..] => {
                    let from = PeerId::from_le_bytes([*a, *b, *c, *d]);
                    let bytes = bytes[HEADER..].to_vec();
                    return Some((from, Received { channel, bytes }));
                }
                [WELCOME] => self.status = Status::Joined,
                [REFUSED, code] => {
                    if let Some(refusal) = Refusal::from_code(*code) {
                        self.status = Status::Refused(refusal);
                    }
                }
                // Not from a relay of this version: dropped.
                _ => {}
            }
        }
    }
}

fn frame(to: PeerId, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER + payload.len());
    bytes.push(DATA);
    bytes.extend_from_slice(&to.to_le_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

impl<T: Transport> Transport for Peer<T> {
    fn max_datagram(&self) -> usize {
        self.inner.max_datagram().saturating_sub(HEADER)
    }

    fn send(&mut self, channel: Channel, bytes: Vec<u8>) -> Result<(), SendError> {
        self.send_to(self.to, channel, bytes)
    }

    fn send_latest(&mut self, bytes: Vec<u8>) -> Result<(), SendError> {
        self.inner.send_latest(frame(self.to, &bytes))
    }

    fn receive(&mut self) -> Option<Received> {
        self.receive_from().map(|(_, received)| received)
    }
}
