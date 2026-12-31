//! A network between two endpoints, A and B, that delays, jitters, loses, reorders and duplicates
//! what they send, all from a seed. The same seed and the same sends give the same arrivals at the
//! same times, on every platform, so a run that failed can run again the same way.
//!
//! There is no clock. Time is a `u64` in a unit the caller picks, such as ticks or microseconds,
//! and the caller moves it forward. Delays are in the same unit.
//!
//! Each endpoint is a [`Transport`], the small trait that the real transport also implements.
//! It carries datagrams, and reliable messages as WebTransport's streams do
//! (see `docs/decisions/0006-transport.md`).
//!
//! ```
//! use kepler_netsim::{Channel, Chance, Impairments, Network, Side, Transport};
//!
//! let lag = Impairments { delay: 9, loss: Chance::percent(2), ..Impairments::NONE };
//! let mut network = Network::symmetric(7, lag);
//! network.endpoint(Side::A).send(Channel::Message, b"join".to_vec())?;
//! network.advance_to(network.next_arrival(Side::B).unwrap());
//! let message = network.endpoint(Side::B).receive().unwrap();
//! assert_eq!(message.bytes, b"join");
//! # Ok::<(), kepler_netsim::SendError>(())
//! ```

mod rng;

use std::collections::BTreeMap;
use std::fmt;

use rng::Rng;

/// A moment of the simulation, in the caller's unit.
pub type Time = u64;

/// How likely something is, in parts per million, so that it needs no floats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Chance(u32);

impl Chance {
    const MILLION: u32 = 1_000_000;
    pub const NEVER: Chance = Chance(0);
    pub const ALWAYS: Chance = Chance(Self::MILLION);

    /// `n` in a million, at most all of them.
    pub const fn per_million(n: u32) -> Chance {
        Chance(if n > Self::MILLION { Self::MILLION } else { n })
    }

    /// `n` in a hundred, at most all of them.
    pub const fn percent(n: u32) -> Chance {
        Chance::per_million(n.saturating_mul(10_000))
    }

    /// Parts per million.
    pub const fn get(self) -> u32 {
        self.0
    }

    /// Draws only when it can go either way, so a chance that is off draws nothing.
    fn happens(self, rng: &mut Rng) -> bool {
        match self.0 {
            0 => false,
            Self::MILLION => true,
            n => rng.below(u64::from(Self::MILLION)) < u64::from(n),
        }
    }
}

/// What a link does to the packets on it, in one direction. Each impairment is off by default and
/// draws from its own seeded stream, so turning one on changes nothing in what the others do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Impairments {
    /// How long each packet takes.
    pub delay: Time,
    /// Each packet takes up to this much longer, any amount from 0 on, the same chance for each.
    /// Packets sent close together then arrive out of order.
    pub jitter: Time,
    /// The chance that a packet never arrives. A reliable message sends its packet again.
    pub loss: Chance,
    /// The chance that a datagram arrives twice. Each copy has its own jitter.
    pub duplicate: Chance,
    /// The chance that a packet is held back [`Impairments::reorder_hold`] longer, so that later
    /// ones overtake it.
    pub reorder: Chance,
    /// How much longer a reordered packet takes.
    pub reorder_hold: Time,
    /// How long after a lost packet a reliable message sends it again. 0 means one round trip,
    /// twice the delay, as QUIC finds a loss within about one.
    pub retransmit: Time,
    /// Bytes in one packet. A larger datagram is refused, and a larger message is split into
    /// packets that are each lost or not.
    pub mtu: usize,
}

impl Impairments {
    /// A perfect link: everything arrives at once, in order. A packet holds 1200 bytes, as a QUIC
    /// datagram can on most paths.
    pub const NONE: Impairments = Impairments {
        delay: 0,
        jitter: 0,
        loss: Chance::NEVER,
        duplicate: Chance::NEVER,
        reorder: Chance::NEVER,
        reorder_hold: 0,
        retransmit: 0,
        mtu: 1200,
    };

    fn retransmit_after(&self) -> Time {
        match self.retransmit {
            0 => self.delay.saturating_mul(2).max(1),
            after => after,
        }
    }
}

impl Default for Impairments {
    fn default() -> Self {
        Impairments::NONE
    }
}

/// How a message travels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Channel {
    /// Unreliable: lost, duplicated or reordered, as the link likes. At most one packet.
    Datagram,
    /// Reliable, on a stream of its own: it arrives once and whole, but may overtake or fall
    /// behind other messages.
    Message,
    /// Reliable and ordered: it arrives once and whole, after every ordered message sent before it.
    Ordered,
}

/// What arrived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Received {
    pub channel: Channel,
    pub bytes: Vec<u8>,
}

/// Why a send was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendError {
    /// A datagram must fit one packet. Send it as a message instead.
    TooLarge { len: usize, max: usize },
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SendError::TooLarge { len, max } => write!(
                f,
                "a datagram of {len} bytes is larger than one packet, {max} bytes: send a message"
            ),
        }
    }
}

impl std::error::Error for SendError {}

/// One end of a connection. The simulator implements it here, the wire lane for the real
/// transport. Neither blocks: `receive` gives what has arrived, or nothing.
pub trait Transport {
    /// The most bytes one datagram may hold.
    fn max_datagram(&self) -> usize;
    fn send(&mut self, channel: Channel, bytes: Vec<u8>) -> Result<(), SendError>;
    /// Sends a message that only matters until the next one sent this way, such as a snapshot
    /// too large for a datagram. A transport may drop one that hasn't gone out yet once a newer
    /// one comes, but must deliver the newest. [`send`](Transport::send) on
    /// [`Channel::Message`] never drops: all of those arrive.
    ///
    /// By default it is sent as any other message.
    fn send_latest(&mut self, bytes: Vec<u8>) -> Result<(), SendError> {
        self.send(Channel::Message, bytes)
    }
    fn receive(&mut self) -> Option<Received>;
}

/// One of the two endpoints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    A,
    B,
}

/// What happened on a link, counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Datagrams and messages given to the link.
    pub sent: u64,
    /// Datagrams lost, and messages that can never arrive because every packet is lost.
    pub lost: u64,
    /// Extra copies of datagrams.
    pub duplicated: u64,
    /// Packets held back.
    pub reordered: u64,
    /// Packets of messages sent again after a loss.
    pub retransmitted: u64,
    /// Datagrams and messages handed to the receiver, copies included.
    pub delivered: u64,
}

/// The streams that decide how long a packet takes.
#[derive(Clone, Debug)]
struct Timing {
    jitter: Rng,
    reorder: Rng,
}

impl Timing {
    /// How long one packet takes, and whether it was held back. It counts nothing, because the
    /// packet may still be dropped.
    fn travel(&mut self, i: &Impairments) -> (Time, bool) {
        let mut time = i.delay;
        if i.jitter > 0 {
            time = time.saturating_add(self.jitter.below(i.jitter.saturating_add(1)));
        }
        let held = i.reorder.happens(&mut self.reorder);
        if held {
            time = time.saturating_add(i.reorder_hold);
        }
        (time, held)
    }
}

/// One direction between the endpoints.
///
/// Every datagram draws the same numbers, lost or not, duplicated or not, and copies draw from
/// streams of their own. So turning loss or duplicates on changes nothing in when the other
/// packets arrive.
#[derive(Clone, Debug)]
struct Link {
    impairments: Impairments,
    loss: Rng,
    duplicate: Rng,
    original: Timing,
    copy: Timing,
    /// Ordered by arrival, then by when the link took it.
    queue: BTreeMap<(Time, u64), Received>,
    next: u64,
    /// When the last ordered message arrives. `None` once one never will.
    ordered: Option<Time>,
    stats: Stats,
}

impl Link {
    fn new(seed: u64, direction: u64, impairments: Impairments) -> Self {
        let stream = |n: u64| Rng::new(seed, direction * 8 + n);
        Link {
            impairments,
            loss: stream(0),
            duplicate: stream(1),
            original: Timing {
                jitter: stream(2),
                reorder: stream(3),
            },
            copy: Timing {
                jitter: stream(4),
                reorder: stream(5),
            },
            queue: BTreeMap::new(),
            next: 0,
            ordered: Some(0),
            stats: Stats::default(),
        }
    }

    fn push(&mut self, at: Time, channel: Channel, bytes: Vec<u8>) {
        self.queue
            .insert((at, self.next), Received { channel, bytes });
        self.next += 1;
    }

    fn send(&mut self, now: Time, channel: Channel, bytes: Vec<u8>) -> Result<(), SendError> {
        let mtu = self.impairments.mtu.max(1);
        if channel == Channel::Datagram && bytes.len() > mtu {
            return Err(SendError::TooLarge {
                len: bytes.len(),
                max: mtu,
            });
        }
        self.stats.sent += 1;
        if channel == Channel::Datagram {
            let i = self.impairments;
            let lost = i.loss.happens(&mut self.loss);
            let duplicated = i.duplicate.happens(&mut self.duplicate);
            let (time, held) = self.original.travel(&i);
            let (copy_time, copy_held) = self.copy.travel(&i);
            if lost {
                self.stats.lost += 1;
                return Ok(());
            }
            if duplicated {
                self.stats.duplicated += 1;
                self.stats.reordered += u64::from(copy_held);
                self.push(now.saturating_add(copy_time), channel, bytes.clone());
            }
            self.stats.reordered += u64::from(held);
            self.push(now.saturating_add(time), channel, bytes);
            return Ok(());
        }
        // A message arrives when its last packet does.
        let packets = bytes.len().div_ceil(mtu).max(1);
        let mut arrival = Some(now);
        for _ in 0..packets {
            let packet = self.reliable_packet(now);
            arrival = arrival.zip(packet).map(|(a, b)| a.max(b));
        }
        if channel == Channel::Ordered {
            arrival = arrival.zip(self.ordered).map(|(a, b)| a.max(b));
            self.ordered = arrival;
        }
        match arrival {
            Some(at) => self.push(at, channel, bytes),
            None => self.stats.lost += 1,
        }
        Ok(())
    }

    /// When a packet of a reliable message arrives, after as many tries as it takes. `None` if
    /// every packet is lost.
    fn reliable_packet(&mut self, now: Time) -> Option<Time> {
        if self.impairments.loss == Chance::ALWAYS {
            return None;
        }
        let mut sent = now;
        while self.impairments.loss.happens(&mut self.loss) {
            self.stats.retransmitted += 1;
            sent = sent.saturating_add(self.impairments.retransmit_after());
        }
        let (time, held) = self.original.travel(&self.impairments);
        self.stats.reordered += u64::from(held);
        Some(sent.saturating_add(time))
    }

    fn receive(&mut self, now: Time) -> Option<Received> {
        let entry = self.queue.first_entry().filter(|e| e.key().0 <= now)?;
        self.stats.delivered += 1;
        Some(entry.remove())
    }
}

/// Two endpoints and the links between them.
#[derive(Clone, Debug)]
pub struct Network {
    now: Time,
    /// A to B, then B to A.
    links: [Link; 2],
}

impl Network {
    /// A network whose two directions may differ, such as a slow upload.
    pub fn new(seed: u64, a_to_b: Impairments, b_to_a: Impairments) -> Self {
        Network {
            now: 0,
            links: [Link::new(seed, 0, a_to_b), Link::new(seed, 1, b_to_a)],
        }
    }

    /// A network with the same impairments both ways, each way drawing its own numbers.
    pub fn symmetric(seed: u64, impairments: Impairments) -> Self {
        Network::new(seed, impairments, impairments)
    }

    pub fn now(&self) -> Time {
        self.now
    }

    /// Moves time forward to `time`. Time never goes back: the caller has a bug if it asks.
    ///
    /// # Panics
    ///
    /// If `time` is before now.
    pub fn advance_to(&mut self, time: Time) {
        assert!(
            time >= self.now,
            "time goes back from {} to {time}",
            self.now
        );
        self.now = time;
    }

    /// Moves time forward by `by`.
    pub fn advance(&mut self, by: Time) {
        self.advance_to(self.now.saturating_add(by));
    }

    /// The endpoint on `side`: what it sends goes to the other side.
    pub fn endpoint(&mut self, side: Side) -> Endpoint<'_> {
        let [a_to_b, b_to_a] = &mut self.links;
        let (outgoing, incoming) = match side {
            Side::A => (a_to_b, b_to_a),
            Side::B => (b_to_a, a_to_b),
        };
        Endpoint {
            now: self.now,
            outgoing,
            incoming,
        }
    }

    /// When the next packet reaches `side`, if any is on its way.
    pub fn next_arrival(&self, side: Side) -> Option<Time> {
        let (&(at, _), _) = self.link_to(side).queue.first_key_value()?;
        Some(at)
    }

    /// How many datagrams and messages are on their way to `side`.
    pub fn in_flight(&self, side: Side) -> usize {
        self.link_to(side).queue.len()
    }

    /// What happened to what `side` sent.
    pub fn stats(&self, side: Side) -> Stats {
        self.link_from(side).stats
    }

    fn link_from(&self, side: Side) -> &Link {
        &self.links[match side {
            Side::A => 0,
            Side::B => 1,
        }]
    }

    fn link_to(&self, side: Side) -> &Link {
        &self.links[match side {
            Side::A => 1,
            Side::B => 0,
        }]
    }
}

/// One endpoint of a [`Network`], at the network's present time.
#[derive(Debug)]
pub struct Endpoint<'a> {
    now: Time,
    outgoing: &'a mut Link,
    incoming: &'a mut Link,
}

impl Transport for Endpoint<'_> {
    fn max_datagram(&self) -> usize {
        self.outgoing.impairments.mtu.max(1)
    }

    fn send(&mut self, channel: Channel, bytes: Vec<u8>) -> Result<(), SendError> {
        self.outgoing.send(self.now, channel, bytes)
    }

    fn receive(&mut self) -> Option<Received> {
        self.incoming.receive(self.now)
    }
}
