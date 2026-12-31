//! A relay that forwards packets between peers that can't reach each other, such as two players
//! behind home routers. It never sees game state: it reads a room id and a peer id in a header of
//! five bytes or fewer, and forwards the rest as opaque bytes, unchanged. Peers find each other,
//! and agree on a room, through a [`Lobby`] joined by code: see [`lobby`].
//!
//! Each peer has one connection to the relay, any [`Transport`]: a WebTransport socket of
//! `kepler-wire` in `kepler relay serve`, an in-memory one in tests. It joins a room with an id of
//! its own choosing, then sends to one peer of the room or to all of them. Datagrams stay
//! datagrams and reliable messages stay reliable: the relay forwards each on the channel it came
//! on. Ordered messages from one peer arrive in the order that peer sent them.
//!
//! ```text
//! peer → relay   Join     on the ordered channel: J, room u64, peer u32
//! relay → peer   Welcome  on the ordered channel: W, most peers of a room u32
//!                Refused  on the ordered channel: R, why u8
//! peer → relay   Data     on any channel: D, to u32 (ALL for every other peer), payload
//! relay → peer   Data     on the same channel: D, from u32, the same payload
//! peer → relay   Start    on the ordered channel: S, to u32, payload
//!                Piece    on the ordered channel: P, to u32, payload
//!                End      on the ordered channel: E, to u32, payload
//! relay → peer   the same, with from u32 in place of to
//!                Left     on the ordered channel: L, peer u32
//! ```
//!
//! A payload too large for one frame goes as a Start, Pieces and an End. The relay forwards them
//! as it forwards data, and never puts pieces together: [`Peer`] does. A peer that joined, or
//! came back, in the middle of a transfer gets pieces without their Start, and drops them. When a
//! peer leaves, the relay tells the others of its room with a Left, so that they drop what it
//! didn't finish. So each peer of the room, the receiver itself included as a peer may send to
//! its own id, has at most one message unfinished, and the welcome says how many peers a room
//! holds: [`Peer`] holds that many unfinished messages, and never drops one that a peer of its
//! room sends.
//!
//! Numbers are little-endian. [`Relay`] does no I/O and reads no clock: the caller hands it each
//! connection and the time. [`Peer`] wraps a peer's connection and is a [`Transport`] itself, so
//! `kepler-wire`'s client and server can talk through the relay as they do through a socket.
//!
//! The relay drops data that arrives before the join. A message on a stream of its own could
//! overtake the join, so [`Peer`] holds its reliable sends until the relay welcomed it. It also
//! holds a snapshot while its connection still owes the last one that went in pieces, so that
//! snapshots replace each other however large they are. It holds one snapshot for each peer it
//! sends to, so that a snapshot for one never replaces one for another.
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

use std::collections::{BTreeMap, VecDeque};
use std::fmt;

pub mod lobby;

pub use lobby::{
    BadCode, Code, Lobby, LobbyClient, LobbyEvent, LobbyLimits, LobbyRefusal, Member, Start, View,
};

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
const START: u8 = b'S';
const PIECE: u8 = b'P';
const END: u8 = b'E';
const LEFT: u8 = b'L';
const JOIN_LEN: usize = 1 + 8 + 4;
/// How many messages one connection may hand over in one [`Relay::pump`], so that the others
/// get their turn.
const PER_PUMP: usize = 64;
const MICROS: i128 = 1_000_000;
/// The most bytes of one reliable frame that [`Peer`] sends: a client of `kepler-wire`'s socket
/// sends at most 64 KiB on a stream. Larger sends go in pieces.
const FRAME: usize = 1 << 16;
/// The most bytes of one reliable send through [`Peer`], as a server of `kepler-wire` sends.
pub const MOST_MESSAGE: usize = 1 << 24;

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
            // The others drop what it didn't finish, before a newcomer can take its id.
            let others: Vec<Link> = peers.values().copied().collect();
            if others.is_empty() {
                self.rooms.remove(&room);
            }
            let left = frame(LEFT, peer, &[]);
            for other in others {
                if let Some(slot) = self.links.get_mut(&other) {
                    // Five bytes on a reliable channel always fit.
                    let _ = slot.transport.send(Channel::Ordered, left.clone());
                }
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
            (Some(&(DATA | START | PIECE | END)), Some((room, me))) if bytes.len() >= HEADER => {
                self.forward(from, room, me, Received { channel, bytes });
            }
            (Some(&(DATA | START | PIECE | END)), None) => self.stats.dropped += 1,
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
        let answer = match refusal {
            Some(refusal) => {
                self.stats.refused += 1;
                vec![REFUSED, refusal.code()]
            }
            None => {
                slot.seat = Some((room, peer));
                self.rooms.entry(room).or_default().insert(peer, link);
                let peers = u32::try_from(self.limits.peers_per_room).unwrap_or(u32::MAX);
                let mut welcome = vec![WELCOME];
                welcome.extend_from_slice(&peers.to_le_bytes());
                welcome
            }
        };
        // An answer of five bytes on a reliable channel always fits.
        let _ = slot.transport.send(Channel::Ordered, answer);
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
///
/// Until the relay welcomed it, a peer holds its reliable sends, so none can overtake the join
/// and be dropped: it sends them as soon as a send or a receive sees the welcome. Of those that
/// [`send_latest`](Transport::send_latest) held, only the newest for each peer goes. A refusal
/// drops them.
/// Datagrams go at once, and the relay drops those that come before the join.
///
/// A reliable send may have up to [`MOST_MESSAGE`] bytes. One that doesn't fit in a frame of
/// 64 KiB, the most a client of `kepler-wire`'s socket sends, goes in pieces on the ordered
/// channel, and arrives whole, as an ordered message.
///
/// A snapshot of `send_latest` that goes in pieces can't be taken back once it was handed over.
/// So a peer holds the newest snapshot while the transport still owes a frame or more of the last
/// one in pieces, as the `unsent` of [`join`](Peer::join) says, and each send or receive looks
/// again. Newer snapshots replace the one that waits for the same peer, of any size.
///
/// Snapshots for different peers never replace each other. The transport's own `send_latest`
/// may keep only one snapshot, of any peer, so only the first peer that a small snapshot goes to
/// uses it. A small snapshot for another peer goes as a message, and waits like one in pieces.
///
/// It holds the unfinished messages of every peer of the room, itself included, up to
/// [`MOST_MESSAGE`] each: as many as the welcome says a room holds. A message past that, which a relay of this
/// version never sends, is dropped.
pub struct Peer<T> {
    inner: T,
    status: Status,
    to: PeerId,
    /// Reliable frames sent before the welcome, in order.
    held: Vec<(Channel, Vec<u8>)>,
    /// The newest snapshot of `send_latest` for each peer that hasn't gone yet.
    latest: BTreeMap<PeerId, Vec<u8>>,
    /// The peer whose small snapshots go through the transport's `send_latest`.
    slot: Option<PeerId>,
    /// The peer that the last snapshot went to, so that the others get their turn.
    last_to: Option<PeerId>,
    /// How many bytes the transport hasn't written yet.
    unsent: fn(&T) -> usize,
    /// A snapshot went in pieces or as a message, and the transport may still owe it.
    transfer: bool,
    /// Data that arrived while the peer looked for the welcome.
    inbox: VecDeque<(PeerId, Received)>,
    /// The message in pieces from each sender, or None while one that is dropped ends.
    pieces: BTreeMap<PeerId, Option<Vec<u8>>>,
    /// The bytes that `pieces` holds.
    assembling: usize,
    /// The most bytes that `pieces` may hold, from the welcome.
    most_assembling: usize,
}

impl<T: Transport> Peer<T> {
    /// Asks the relay to join `room` as `me`. `unsent` says how many bytes `inner` hasn't
    /// written yet, as `kepler_wire::socket::Connection::unsent` does: a peer holds a snapshot
    /// while it is a frame or more after one that went in pieces. A transport that writes all at
    /// once, such as one in memory, answers 0.
    pub fn join(
        mut inner: T,
        room: Room,
        me: PeerId,
        unsent: fn(&T) -> usize,
    ) -> Result<Self, SendError> {
        let mut join = Vec::with_capacity(JOIN_LEN);
        join.push(JOIN);
        join.extend_from_slice(&room.to_le_bytes());
        join.extend_from_slice(&me.to_le_bytes());
        inner.send(Channel::Ordered, join)?;
        Ok(Peer {
            inner,
            status: Status::Joining,
            to: ALL,
            held: vec![],
            latest: BTreeMap::new(),
            slot: None,
            last_to: None,
            unsent,
            transfer: false,
            inbox: VecDeque::new(),
            pieces: BTreeMap::new(),
            assembling: 0,
            most_assembling: 0,
        })
    }

    /// The most bytes of unfinished messages that it holds: [`MOST_MESSAGE`] for each peer that
    /// the room may hold, itself included, as a peer may send to its own id. 0 until the welcome.
    pub fn most_unfinished(&self) -> usize {
        self.most_assembling
    }

    /// The bytes of messages in pieces that haven't ended, of all senders.
    pub fn unfinished(&self) -> usize {
        self.assembling
    }

    /// Changes only once something is received or sent.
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
        if channel == Channel::Datagram {
            let max = self.max_datagram();
            if bytes.len() > max {
                return Err(SendError::TooLarge {
                    len: bytes.len(),
                    max,
                });
            }
            return self.inner.send(channel, frame(DATA, to, &bytes));
        }
        too_large(&bytes)?;
        self.look_for_welcome();
        let _ = self.send_waiting();
        if HEADER + bytes.len() <= FRAME {
            return self.out(channel, frame(DATA, to, &bytes));
        }
        for piece in pieces(to, &bytes) {
            self.out(Channel::Ordered, piece)?;
        }
        Ok(())
    }

    /// Sends the snapshots that wait, unless the peer waits for the welcome or the last
    /// snapshot in pieces or as a message hasn't gone out.
    fn send_waiting(&mut self) -> Result<(), SendError> {
        if self.status == Status::Joining {
            return Ok(());
        }
        loop {
            if self.transfer && (self.unsent)(&self.inner) >= FRAME {
                return Ok(());
            }
            self.transfer = false;
            // The peer after the last one, so that no peer waits behind the others for ever.
            let after = self.last_to.and_then(|to| to.checked_add(1));
            let next = after
                .and_then(|after| self.latest.range(after..).next())
                .or_else(|| self.latest.iter().next())
                .map(|(to, _)| *to);
            let Some(to) = next else {
                return Ok(());
            };
            let bytes = self.latest.remove(&to).expect("just found");
            self.last_to = Some(to);
            if HEADER + bytes.len() <= FRAME && self.slot.is_none_or(|slot| slot == to) {
                self.slot = Some(to);
                self.inner.send_latest(frame(DATA, to, &bytes))?;
                continue;
            }
            self.transfer = true;
            if HEADER + bytes.len() <= FRAME {
                self.inner.send(Channel::Message, frame(DATA, to, &bytes))?;
                continue;
            }
            for piece in pieces(to, &bytes) {
                self.inner.send(Channel::Ordered, piece)?;
            }
        }
    }

    /// What another peer sent, and who it is.
    pub fn receive_from(&mut self) -> Option<(PeerId, Received)> {
        // Only a closed connection fails, and then every send fails.
        let _ = self.send_waiting();
        if let Some(got) = self.inbox.pop_front() {
            return Some(got);
        }
        loop {
            let received = self.inner.receive()?;
            if let Some(got) = self.read(received) {
                return Some(got);
            }
        }
    }

    /// Sends a reliable frame, or holds it until the welcome.
    fn out(&mut self, channel: Channel, frame: Vec<u8>) -> Result<(), SendError> {
        if self.status == Status::Joining {
            self.held.push((channel, frame));
            Ok(())
        } else {
            self.inner.send(channel, frame)
        }
    }

    /// Reads what arrived while the peer waits for its answer, and keeps the data for later.
    fn look_for_welcome(&mut self) {
        while self.status == Status::Joining {
            let Some(received) = self.inner.receive() else {
                return;
            };
            if let Some(got) = self.read(received) {
                self.inbox.push_back(got);
            }
        }
    }

    /// What a frame from the relay holds for the caller, if anything.
    fn read(&mut self, received: Received) -> Option<(PeerId, Received)> {
        let Received { channel, bytes } = received;
        match bytes.as_slice() {
            [
                kind @ (DATA | START | PIECE | END),
                a,
                b,
                c,
                d,
                payload @ ..,
            ] => {
                let from = PeerId::from_le_bytes([*a, *b, *c, *d]);
                let whole = |bytes: Vec<u8>| (from, Received { channel, bytes });
                if channel != Channel::Ordered {
                    // Pieces come only on the ordered channel.
                    return (*kind == DATA).then(|| whole(payload.to_vec()));
                }
                if *kind == DATA {
                    // A sender sends its pieces one after the other: one it didn't end is lost.
                    self.forget(from);
                    return Some(whole(payload.to_vec()));
                }
                let mut so_far = if *kind == START {
                    self.forget(from);
                    Some(Vec::new())
                } else {
                    // Pieces without their start, such as of a transfer that began before this
                    // peer joined, are dropped.
                    self.pieces.remove(&from)?
                };
                if let Some(bytes) = &mut so_far {
                    let len = bytes.len() + payload.len();
                    if len <= MOST_MESSAGE
                        && self.assembling + payload.len() <= self.most_assembling
                    {
                        bytes.extend_from_slice(payload);
                        self.assembling += payload.len();
                    } else {
                        self.assembling -= bytes.len();
                        so_far = None;
                    }
                }
                if *kind != END {
                    self.pieces.insert(from, so_far);
                    return None;
                }
                let bytes = so_far?;
                self.assembling -= bytes.len();
                Some(whole(bytes))
            }
            [LEFT, a, b, c, d] => {
                self.forget(PeerId::from_le_bytes([*a, *b, *c, *d]));
                None
            }
            [WELCOME, a, b, c, d] if self.status == Status::Joining => {
                self.status = Status::Joined;
                // Each peer of a full room, with one message unfinished at most. The relay
                // forwards a send to its own id, so this peer counts too.
                let peers = u32::from_le_bytes([*a, *b, *c, *d]);
                self.most_assembling = usize::try_from(peers)
                    .unwrap_or(usize::MAX)
                    .saturating_mul(MOST_MESSAGE);
                // Each frame fits what a client sends, so only a closed connection fails, and
                // then every send fails.
                for (channel, frame) in std::mem::take(&mut self.held) {
                    let _ = self.inner.send(channel, frame);
                }
                let _ = self.send_waiting();
                None
            }
            [REFUSED, code] => {
                if let Some(refusal) = Refusal::from_code(*code) {
                    self.status = Status::Refused(refusal);
                    self.held.clear();
                    self.latest.clear();
                }
                None
            }
            // Not from a relay of this version: dropped.
            _ => None,
        }
    }

    /// Drops what `from` hasn't finished sending.
    fn forget(&mut self, from: PeerId) {
        if let Some(Some(bytes)) = self.pieces.remove(&from) {
            self.assembling -= bytes.len();
        }
    }
}

/// The frames of a payload too large for one: a start, pieces and an end.
fn pieces(to: PeerId, bytes: &[u8]) -> impl Iterator<Item = Vec<u8>> {
    let parts = bytes.len().div_ceil(FRAME - HEADER);
    bytes
        .chunks(FRAME - HEADER)
        .enumerate()
        .map(move |(i, part)| {
            let kind = match i {
                0 => START,
                _ if i + 1 == parts => END,
                _ => PIECE,
            };
            frame(kind, to, part)
        })
}

fn too_large(bytes: &[u8]) -> Result<(), SendError> {
    if bytes.len() > MOST_MESSAGE {
        return Err(SendError::TooLarge {
            len: bytes.len(),
            max: MOST_MESSAGE,
        });
    }
    Ok(())
}

fn frame(kind: u8, to: PeerId, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER + payload.len());
    bytes.push(kind);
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

    /// One that doesn't fit in a frame goes in pieces, as an ordered message. See [`Peer`].
    fn send_latest(&mut self, bytes: Vec<u8>) -> Result<(), SendError> {
        too_large(&bytes)?;
        self.look_for_welcome();
        self.latest.insert(self.to, bytes);
        self.send_waiting()
    }

    fn receive(&mut self) -> Option<Received> {
        self.receive_from().map(|(_, received)| received)
    }
}
