//! Rollback for peer-to-peer games, such as fighting and racing games. No server runs the game:
//! each peer runs it, guesses the inputs of the others, and runs again when a real one arrives.
//!
//! A [`Session`] runs one peer's copy of the game:
//!
//! - It keeps the snapshot of each tick from the oldest one that some player's input is still
//!   missing for. Kepler's snapshots hold the whole state, seeded random streams included, so a tick
//!   that runs again gives the same bits.
//! - A player whose input for a tick hasn't arrived is guessed to hold the last input known of it.
//! - When a real input arrives for a tick that ran with another guess, the next
//!   [`advance`](Session::advance) loads the snapshot of that tick and runs again to the present,
//!   within that frame, and says how many ticks it ran again.
//! - The local player's input goes to a tick a few ticks ahead, the [input delay](Config::delay), so
//!   that it often reaches the others in time and nothing runs again.
//! - Peers send each other inputs only, never state. Each datagram carries every input that the
//!   other peer hasn't acknowledged yet, so a lost one is sent again with the next.
//!
//! Like `kepler-client`, a session does no I/O and reads no clock: the caller passes a
//! [`Transport`] to each other peer, and calls it once a frame.
//!
//! ```text
//! each frame:
//!     session.receive(peer, link)      for each other peer: inputs and acknowledgements
//!     session.input(pad)               the local input, for a tick `delay` ahead
//!     session.advance()                runs again from a wrong guess, then the next tick
//!     session.send(peer, link)         for each other peer: the inputs it lacks
//! ```
//!
//! **Desyncs.** Every [`check`](Config::check) ticks, peers send each other the state hash of a
//! confirmed tick. If one differs, [`Session::desync`] says where, and the caller stops or warns.
//! Each session keeps a [`Journal`] of the confirmed ticks: their pads and hashes, and with
//! [`Config::systems`] the hash after each system. Each peer saves its own, and
//! `kepler replay compare <a> <b>` names the first tick and the first system whose state differs.
//!
//! **Time.** Peers never start at the same moment, and one that runs ahead has the most to run
//! again, and waits at each late datagram. Each datagram says how far its sender sees itself ahead
//! of the receiver, so [`Session::early`] says how far this peer really is, whatever the lag. The
//! caller runs a little slower until it isn't.
//!
//! **Other peers aren't trusted.** What one sends can make this peer wait, run ticks again or find
//! a desync, but never more than [`Config::window`] ticks a frame, and it holds a bounded number of
//! their inputs and hashes. Only the journal grows, by one entry a tick: a caller that plays for
//! long takes its entries with [`Session::take_entries`].

use kepler_ecs::World;
use kepler_netsim::{Channel, SendError, Transport};
use kepler_replay::Game;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// A game that peers play together: each tick, it takes one input of each player.
pub trait Pads: Game {
    /// One player's input for one tick, such as the buttons held. A player whose input is missing is
    /// guessed to hold the last one, so a pad should say what is held rather than what changed.
    ///
    /// Pads go between peers as JSON, so a pad's JSON must keep every bit that the game reads, and
    /// must encode: no NaN, and no map with keys that aren't strings or numbers. The session
    /// compares pads by their JSON too, not by `PartialEq`: a guess of `0.0` and a real `-0.0`
    /// differ, and the tick runs again.
    type Pad: Clone + Default + fmt::Debug + Serialize + DeserializeOwned;

    /// Gives the game each player's pad for the tick that runs next, in the order of the players.
    fn pads(&mut self, pads: &[Self::Pad]);

    /// Runs one tick, as [`Game::tick`] does, and calls `after` with the name of each system and
    /// the world after it. The session asks for it only with [`Config::systems`], to say which
    /// system a desync starts in. Without an override, the whole tick is one system, `tick`.
    ///
    /// # Errors
    /// If a system wrote a NaN or an infinity.
    fn tick_each(
        &mut self,
        after: &mut dyn FnMut(&'static str, &World),
    ) -> Result<(), kepler_ecs::Error> {
        self.tick()?;
        after("tick", self.world());
        Ok(())
    }
}

/// How a session runs. Every peer uses the same, except [`me`](Config::me).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// How many players play, one per peer.
    pub players: usize,
    /// Which of them this peer is.
    pub me: usize,
    /// How many ticks after the frame it was given in a local input goes in. The first `delay`
    /// ticks have the default pad for everybody.
    pub delay: u64,
    /// The most ticks that the session runs past the oldest tick that some input is missing for.
    /// Past them it waits. It keeps one snapshot more than this.
    pub window: u64,
    /// The most inputs in one datagram.
    pub most_pads: usize,
    /// Peers compare the state hash of every tick that is a multiple of this. 0 compares none.
    pub check: u64,
    /// Whether the [`Journal`] keeps the hash after each system of each tick, to name the system
    /// where a desync starts. Each system of each tick that runs, again or not, then hashes the
    /// world.
    pub systems: bool,
}

impl Config {
    /// 2 ticks of input delay, 8 ticks of window, and a check every 10 ticks, without the hashes
    /// of systems.
    #[must_use]
    pub const fn new(players: usize, me: usize) -> Self {
        Config {
            players,
            me,
            delay: 2,
            window: 8,
            most_pads: 32,
            check: 10,
            systems: false,
        }
    }
}

/// What went wrong.
#[derive(Debug)]
pub enum Error {
    /// The game's state can't be saved or loaded, or a system wrote a NaN. The session can't go on.
    Game(kepler_ecs::Error),
    /// The transport refused a datagram.
    Send(SendError),
    /// The config can't work, and why.
    Config(&'static str),
    /// A pad can't be written as JSON, such as one with a map whose keys are tuples.
    Encode(serde_json::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Game(e) => write!(f, "the game: {e}"),
            Error::Send(e) => write!(f, "the transport: {e}"),
            Error::Config(why) => write!(f, "the config: {why}"),
            Error::Encode(e) => write!(f, "a pad as JSON: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<kepler_ecs::Error> for Error {
    fn from(e: kepler_ecs::Error) -> Self {
        Error::Game(e)
    }
}

impl From<SendError> for Error {
    fn from(e: SendError) -> Self {
        Error::Send(e)
    }
}

/// What one [`advance`](Session::advance) did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Advance {
    /// How many ticks it loaded back and ran again, because a guess was wrong. 0 if none.
    pub rolled_back: u64,
    /// Whether it ran the next tick. It waits while an input it needs is too old to guess.
    pub ran: bool,
    /// A desync that this frame found. Only the first one of a session is said.
    pub desync: Option<Desync>,
}

/// Two peers that have different states after the same confirmed tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Desync {
    /// The tick whose hashes differ. An earlier tick that wasn't compared may differ too: the
    /// journals have every tick.
    pub tick: u64,
    /// The other player.
    pub peer: usize,
    pub mine: u64,
    pub theirs: u64,
}

/// One confirmed tick, as a peer ran it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub tick: u64,
    /// Each player's pad, as JSON.
    pub pads: Vec<serde_json::Value>,
    /// The state hash after the tick.
    pub hash: u64,
    /// The name of each system and the state hash after it, in the order they ran. Empty without
    /// [`Config::systems`].
    pub systems: Vec<(String, u64)>,
}

/// What a peer ran: every confirmed tick from the start of the session, or since the caller last
/// [took them](Session::take_entries). Peers that ran the same have the same journal, but for
/// [`me`](Journal::me) and [`desync`](Journal::desync).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    /// The [`NAME`](Game::NAME) of the game.
    pub game: String,
    pub players: usize,
    /// The player who wrote it.
    pub me: usize,
    pub desync: Option<Desync>,
    pub ticks: Vec<Entry>,
}

/// Where two journals part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parting {
    /// Every tick that both have is the same. How many that is.
    Same(u64),
    /// They aren't of the same game, or not of the same players.
    Unlike(&'static str),
    /// The first tick whose pads or state differ.
    At {
        tick: u64,
        /// Whether its pads differ. Then the state needn't be at fault.
        pads: bool,
        /// Whether the state after it differs.
        state: bool,
        /// The first system after which the state differs. `None` if a journal lacks the hashes of
        /// systems, or they have other systems.
        system: Option<String>,
    },
}

impl Journal {
    /// Where this journal and `other` part.
    #[must_use]
    pub fn compare(&self, other: &Journal) -> Parting {
        if self.game != other.game {
            return Parting::Unlike("they are of different games");
        }
        if self.players != other.players {
            return Parting::Unlike("they have different players");
        }
        let both = self.ticks.iter().zip(&other.ticks);
        for (a, b) in both {
            if a.tick != b.tick {
                return Parting::Unlike("their ticks don't count alike");
            }
            let (pads, state) = (a.pads != b.pads, a.hash != b.hash);
            if pads || state {
                let names = |e: &Entry| e.systems.iter().map(|s| s.0.clone()).collect::<Vec<_>>();
                let system = (!a.systems.is_empty() && names(a) == names(b))
                    .then(|| a.systems.iter().zip(&b.systems).find(|(x, y)| x.1 != y.1))
                    .flatten()
                    .map(|(x, _)| x.0.clone());
                return Parting::At {
                    tick: a.tick,
                    pads,
                    state,
                    system,
                };
            }
        }
        Parting::Same(self.ticks.len().min(other.ticks.len()) as u64)
    }
}

/// What happened in a session, counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Frames that ran ticks again.
    pub rollbacks: u64,
    /// Ticks run again, in all.
    pub rolled_back: u64,
    /// The most ticks that one frame ran again.
    pub most_rolled_back: u64,
    /// Frames that waited for the inputs of others.
    pub waited: u64,
    /// Datagrams that weren't one of a session's.
    pub dropped: u64,
    /// Ticks whose hash was compared with that of another peer.
    pub checked: u64,
}

/// Pads past this many ticks after the one that runs next are dropped: no peer runs that far ahead,
/// so only a broken one sends them. Hashes of other peers that come this much too late too.
const MOST_AHEAD: u64 = 1024;

/// How many of its last checked hashes a peer sends with each datagram, so that a lost one comes
/// again with the next.
const SENT_HASHES: usize = 4;

/// What peers send each other: inputs, and how far they have the receiver's.
#[derive(Serialize, Deserialize)]
struct Packet<P> {
    /// The player who sends.
    from: usize,
    /// The first tick of the receiver's that the sender lacks the input of.
    ack: u64,
    /// The tick of the first pad.
    first: u64,
    pads: Vec<P>,
    /// The sender's state hashes of its last checked ticks.
    #[serde(default)]
    hashes: Vec<(u64, u64)>,
    /// How many ticks the sender ran past what it has heard of the receiver. See
    /// [`Session::early`].
    #[serde(default)]
    lead: i64,
}

/// One peer's copy of the game.
pub struct Session<G: Pads> {
    config: Config,
    game: G,
    /// The tick that runs next, counted from the start of the session.
    tick: u64,
    /// The pads known of each player, by tick.
    known: Vec<BTreeMap<u64, G::Pad>>,
    /// Of each player, the first tick whose pad is missing. All before it are known.
    next: Vec<u64>,
    /// Of each other player, the first of the local ticks whose pad it lacks.
    acked: Vec<u64>,
    /// The pads that each tick ran with, from the oldest unconfirmed tick on.
    used: BTreeMap<u64, Vec<G::Pad>>,
    /// The state before each tick, from the oldest unconfirmed tick on.
    snapshots: BTreeMap<u64, Vec<u8>>,
    /// The oldest tick that ran with a wrong guess.
    wrong: Option<u64>,
    /// The ticks whose hash went into `hashes`.
    settled: u64,
    /// The hash of the state after each confirmed tick, until the caller takes them.
    hashes: Vec<(u64, u64)>,
    /// The hashes of the system of each tick that ran, from the oldest unconfirmed tick on.
    systems: BTreeMap<u64, Vec<(String, u64)>>,
    /// The hashes of the last checked ticks of this peer's, the newest last.
    checked: Vec<(u64, u64)>,
    /// The hashes of this peer's checked ticks, for those of others that come late. Of the last
    /// [`MOST_AHEAD`] ticks.
    mine: BTreeMap<u64, u64>,
    /// Hashes of other peers, by tick and player, for ticks this one hasn't confirmed yet.
    theirs: BTreeMap<(u64, usize), u64>,
    /// The ticks whose hash was compared with each peer's, by tick and player. Of those in `mine`.
    compared: BTreeSet<(u64, usize)>,
    /// The `lead` that each other player said last.
    leads: Vec<i64>,
    desync: Option<Desync>,
    /// Whether the caller has been told of the desync.
    told: bool,
    journal: Journal,
    stats: Stats,
}

impl<G: Pads> Session<G> {
    /// A session that starts from the game's present state, which must be the same on every peer.
    ///
    /// # Errors
    /// If the config can't work, or the state can't be saved.
    pub fn new(game: G, config: Config) -> Result<Self, Error> {
        if config.players == 0 || config.me >= config.players {
            return Err(Error::Config("`me` must be one of the players"));
        }
        if config.window == 0 || config.most_pads == 0 {
            return Err(Error::Config("`window` and `most_pads` must be at least 1"));
        }
        let start: BTreeMap<u64, G::Pad> =
            (0..config.delay).map(|t| (t, G::Pad::default())).collect();
        let snapshots = BTreeMap::from([(0, game.world().save()?)]);
        Ok(Session {
            config,
            game,
            tick: 0,
            known: vec![start; config.players],
            next: vec![config.delay; config.players],
            acked: vec![config.delay; config.players],
            used: BTreeMap::new(),
            snapshots,
            wrong: None,
            settled: 0,
            hashes: vec![],
            systems: BTreeMap::new(),
            checked: vec![],
            mine: BTreeMap::new(),
            theirs: BTreeMap::new(),
            compared: BTreeSet::new(),
            leads: vec![0; config.players],
            desync: None,
            told: false,
            journal: Journal {
                game: G::NAME.to_owned(),
                players: config.players,
                me: config.me,
                desync: None,
                ticks: vec![],
            },
            stats: Stats::default(),
        })
    }

    /// The game, at the tick the session ran up to, guesses included.
    #[must_use]
    pub fn game(&self) -> &G {
        &self.game
    }

    #[must_use]
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The tick that runs next, counted from the start of the session.
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// The first tick that some player's input is missing for. Every tick before it is confirmed.
    #[must_use]
    pub fn confirmed(&self) -> u64 {
        self.next.iter().copied().min().unwrap_or(0)
    }

    #[must_use]
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// The hash of the state after each tick that was confirmed since the last call, in order of
    /// the ticks. Every peer gives the same hash for the same tick, unless the game isn't
    /// deterministic.
    pub fn take_hashes(&mut self) -> Vec<(u64, u64)> {
        std::mem::take(&mut self.hashes)
    }

    /// The first tick whose hash differs from another peer's, if any.
    #[must_use]
    pub fn desync(&self) -> Option<Desync> {
        self.desync
    }

    /// Every confirmed tick that this peer ran. Save it on a desync, to compare it with the other
    /// peer's.
    #[must_use]
    pub fn journal(&self) -> &Journal {
        &self.journal
    }

    /// The entries of the [`journal`](Self::journal) since the last call, in order of the ticks. The
    /// journal forgets them, so that a long session doesn't grow.
    pub fn take_entries(&mut self) -> Vec<Entry> {
        std::mem::take(&mut self.journal.ticks)
    }

    /// The player whom the session waits for, if [`advance`](Self::advance) wouldn't run the next
    /// tick now: the one with the oldest input missing, or who acknowledged the fewest of ours.
    #[must_use]
    pub fn waits_for(&self) -> Option<usize> {
        let others = || (0..self.config.players).filter(|&p| p != self.config.me);
        if self.tick >= self.confirmed() + self.config.window {
            return others().min_by_key(|&p| self.next[p]);
        }
        // A peer needs our inputs to run on, so it never sends its own far past the last of ours
        // that it has. One that does would have us keep and send them all for ever.
        let most = 2 * (self.config.window + self.config.delay) + 1;
        others()
            .min_by_key(|&p| self.acked[p])
            .filter(|&p| self.tick >= self.acked[p] + most)
    }

    /// How many ticks this peer runs ahead of the one furthest behind, by what both see of each
    /// other. Below 0 if it is itself behind them all. About 0 once the peers run side by side, at
    /// any lag that is the same both ways. Slow down a little while it is above 1, so that no peer
    /// always waits and runs the most again.
    #[must_use]
    pub fn early(&self) -> i64 {
        (0..self.config.players)
            .filter(|&p| p != self.config.me)
            .map(|p| (self.lead(p) - self.leads[p]) / 2)
            .max()
            .unwrap_or(0)
    }

    /// How many ticks this peer ran past the last one that it knows `peer` ran.
    fn lead(&self, peer: usize) -> i64 {
        let signed = |tick: u64| i64::try_from(tick).unwrap_or(i64::MAX);
        signed(self.tick) - signed(self.next[peer].saturating_sub(self.config.delay))
    }

    /// The local player's input, for the first tick without one: given each frame, that is the
    /// tick [`delay`](Config::delay) after the one that runs next. A tick that runs without one
    /// takes the last one again. Returns the tick, or `None` while the session waits and every tick
    /// up to the delay has its input.
    pub fn input(&mut self, pad: G::Pad) -> Option<u64> {
        let me = self.config.me;
        let tick = self.next[me];
        if tick > self.tick + self.config.delay {
            return None;
        }
        self.known[me].insert(tick, pad);
        self.next[me] = tick + 1;
        Some(tick)
    }

    /// Reads what arrived from `peer` through `transport`: its inputs, and how far it has ours.
    /// Returns how many of its inputs were new.
    pub fn receive(&mut self, peer: usize, transport: &mut impl Transport) -> usize {
        let mut new = 0;
        while let Some(received) = transport.receive() {
            let packet = (received.channel == Channel::Datagram)
                .then(|| serde_json::from_slice::<Packet<G::Pad>>(&received.bytes).ok())
                .flatten()
                .filter(|p| p.from == peer && peer != self.config.me && peer < self.config.players)
                // The ticks of its pads must count, or they would wrap to other ticks.
                .filter(|p| p.first.checked_add(p.pads.len() as u64).is_some());
            match packet {
                Some(packet) => new += self.take(packet),
                None => self.stats.dropped += 1,
            }
        }
        new
    }

    /// Sends `peer` the local inputs it lacks, and how far this peer has its own. A datagram holds at
    /// most [`Config::most_pads`] of them, and what doesn't fit one goes in more.
    ///
    /// # Errors
    /// If the transport refuses, such as a datagram too small for even one pad, or a pad can't be
    /// written as JSON.
    pub fn send(&mut self, peer: usize, transport: &mut impl Transport) -> Result<(), Error> {
        let me = self.config.me;
        let ack = self.next[peer];
        let pads: Vec<(u64, G::Pad)> = self.known[me]
            .range(self.acked[peer]..self.next[me])
            .map(|(tick, pad)| (*tick, pad.clone()))
            .collect();
        let mut rest = pads.as_slice();
        // The hashes go with the first datagram, as many as fit beside a pad, the newest first.
        let mut hashes = self.checked.clone();
        loop {
            let mut count = rest.len().min(self.config.most_pads);
            let bytes = loop {
                let packet = Packet {
                    from: me,
                    ack,
                    first: rest.first().map_or(self.next[me], |(tick, _)| *tick),
                    pads: rest[..count].iter().map(|(_, pad)| pad.clone()).collect(),
                    hashes: hashes.clone(),
                    lead: self.lead(peer),
                };
                let bytes = serde_json::to_vec(&packet).map_err(Error::Encode)?;
                if bytes.len() <= transport.max_datagram() {
                    break bytes;
                }
                if count > 1 {
                    count /= 2;
                } else if hashes.is_empty() {
                    break bytes;
                } else {
                    hashes.remove(0);
                }
            };
            transport.send(Channel::Datagram, bytes)?;
            hashes.clear();
            rest = &rest[count..];
            if rest.is_empty() {
                return Ok(());
            }
        }
    }

    /// Runs again from the oldest wrong guess to the present, and no further: the same tick, as it
    /// should have been. Returns how many ticks it ran again, 0 if no guess was wrong.
    /// [`advance`](Self::advance) does it first too. Call it before, to see what a correction moved,
    /// such as to smooth it.
    ///
    /// # Errors
    /// If a system wrote a NaN, or the state can't be saved or loaded.
    pub fn correct(&mut self) -> Result<u64, Error> {
        let Some(wrong) = self.wrong.take() else {
            return Ok(0);
        };
        let to = self.tick;
        self.game.world_mut().load(&self.snapshots[&wrong])?;
        self.tick = wrong;
        while self.tick < to {
            self.step()?;
        }
        let rolled_back = to - wrong;
        self.stats.rollbacks += 1;
        self.stats.rolled_back += rolled_back;
        self.stats.most_rolled_back = self.stats.most_rolled_back.max(rolled_back);
        Ok(rolled_back)
    }

    /// Runs again from the oldest wrong guess to the present, then the next tick, unless that
    /// would run too far past the inputs that are missing.
    ///
    /// # Errors
    /// If a system wrote a NaN, or the state can't be saved or loaded.
    pub fn advance(&mut self) -> Result<Advance, Error> {
        let mut advance = Advance {
            rolled_back: self.correct()?,
            ..Advance::default()
        };
        if self.waits_for().is_none() {
            self.step()?;
            advance.ran = true;
        } else {
            self.stats.waited += 1;
        }
        self.settle()?;
        if !self.told {
            advance.desync = self.desync;
            self.told = self.desync.is_some();
        }
        Ok(advance)
    }

    /// Takes a packet of `packet.from`'s.
    fn take(&mut self, packet: Packet<G::Pad>) -> usize {
        let from = packet.from;
        let me = self.config.me;
        // Never past what was sent: a broken peer's ack would skip inputs.
        self.acked[from] = self.acked[from].max(packet.ack.min(self.next[me]));
        // No peer runs further ahead than both windows: a broken one can't slow us for ever.
        let most = i64::try_from(2 * (self.config.window + self.config.delay)).unwrap_or(i64::MAX);
        self.leads[from] = packet.lead.clamp(-most, most);
        let mut new = 0;
        // `receive` checked that the last tick counts.
        let end = packet.first + packet.pads.len() as u64;
        for (tick, pad) in (packet.first..end).zip(packet.pads) {
            if tick < self.next[from] || tick > self.tick + MOST_AHEAD {
                continue;
            }
            if self.known[from].contains_key(&tick) {
                continue;
            }
            if self
                .used
                .get(&tick)
                .is_some_and(|used| !same(&used[from], &pad))
            {
                self.wrong = Some(self.wrong.map_or(tick, |w| w.min(tick)));
            }
            self.known[from].insert(tick, pad);
            new += 1;
        }
        while self.known[from].contains_key(&self.next[from]) {
            self.next[from] += 1;
        }
        let limit = self.settled.saturating_add(MOST_AHEAD);
        for (tick, theirs) in packet.hashes.into_iter().take(SENT_HASHES) {
            if self.config.check == 0 || tick % self.config.check != 0 || tick > limit {
                continue;
            }
            if tick < self.settled {
                // A hash that came late still meets this peer's.
                if let Some(mine) = self.mine.get(&tick).copied() {
                    self.compare(tick, from, mine, theirs);
                }
            } else {
                self.theirs.insert((tick, from), theirs);
            }
        }
        new
    }

    /// Compares a hash of this peer's with one of `peer`'s, for the same tick.
    fn compare(&mut self, tick: u64, peer: usize, mine: u64, theirs: u64) {
        // Each datagram repeats the last hashes: a tick counts once.
        if !self.compared.insert((tick, peer)) {
            return;
        }
        self.stats.checked += 1;
        if mine != theirs && self.desync.is_none() {
            let desync = Desync {
                tick,
                peer,
                mine,
                theirs,
            };
            self.desync = Some(desync);
            self.journal.desync = Some(desync);
        }
    }

    /// The pad of `player` for `tick`: the real one, or the last one known before it.
    fn pad(&self, player: usize, tick: u64) -> G::Pad {
        let known = &self.known[player];
        known
            .range(..=tick)
            .next_back()
            .map(|(_, pad)| pad.clone())
            .unwrap_or_default()
    }

    /// Runs the next tick and saves the state after it.
    fn step(&mut self) -> Result<(), Error> {
        let me = self.config.me;
        if self.next[me] <= self.tick {
            // No local input for this tick: the player holds the last one.
            let pad = self.pad(me, self.tick);
            self.input(pad);
        }
        let pads: Vec<G::Pad> = (0..self.config.players)
            .map(|p| self.pad(p, self.tick))
            .collect();
        self.game.pads(&pads);
        if self.config.systems {
            let mut hashes = vec![];
            let mut failed = None;
            self.game.tick_each(&mut |name, world| match world.hash() {
                Ok(hash) => hashes.push((name.to_owned(), hash)),
                Err(e) => {
                    failed.get_or_insert(e);
                }
            })?;
            if let Some(e) = failed {
                return Err(e.into());
            }
            self.systems.insert(self.tick, hashes);
        } else {
            self.game.tick()?;
        }
        self.used.insert(self.tick, pads);
        self.tick += 1;
        self.snapshots.insert(self.tick, self.game.world().save()?);
        Ok(())
    }

    /// Gives out the hash of each tick that is confirmed now, writes it down, compares it with
    /// those of other peers, and forgets what no rollback needs.
    fn settle(&mut self) -> Result<(), Error> {
        let settled = self.confirmed().min(self.tick);
        for tick in self.settled..settled {
            let snapshot = &self.snapshots[&(tick + 1)];
            // `World::save` puts the hash of the state in bytes 8 to 16.
            let hash = u64::from_le_bytes(snapshot[8..16].try_into().expect("a snapshot's header"));
            self.hashes.push((tick, hash));
            let pads = self.used[&tick].iter().map(serde_json::to_value);
            self.journal.ticks.push(Entry {
                tick,
                pads: pads.collect::<Result<_, _>>().map_err(Error::Encode)?,
                hash,
                systems: self.systems.remove(&tick).unwrap_or_default(),
            });
            if self.config.check != 0 && tick % self.config.check == 0 {
                if self.checked.len() == SENT_HASHES {
                    self.checked.remove(0);
                }
                self.checked.push((tick, hash));
                self.mine.insert(tick, hash);
                let waiting = self.theirs.range((tick, 0)..=(tick, usize::MAX));
                let waiting: Vec<_> = waiting.map(|(&(_, p), &h)| (p, h)).collect();
                for (peer, theirs) in waiting {
                    self.compare(tick, peer, hash, theirs);
                }
            }
        }
        self.settled = self.settled.max(settled);
        self.theirs = self.theirs.split_off(&(settled, 0));
        let late = settled.saturating_sub(MOST_AHEAD);
        self.mine = self.mine.split_off(&late);
        self.compared = self.compared.split_off(&(late, 0));
        self.snapshots = self.snapshots.split_off(&settled);
        self.used = self.used.split_off(&settled);
        self.systems = self.systems.split_off(&settled);
        let me = self.config.me;
        let acked = (0..self.config.players)
            .filter(|&p| p != me)
            .map(|p| self.acked[p])
            .min()
            .unwrap_or(u64::MAX);
        let keep = settled.saturating_sub(1);
        for (player, known) in self.known.iter_mut().enumerate() {
            // The last pad before `settled` stays, as the guess for the ticks after it.
            let from = if player == me { keep.min(acked) } else { keep };
            *known = known.split_off(&from);
        }
        Ok(())
    }
}

/// Whether two pads give the game the same input: the same JSON, and so the same bits. A pad that
/// can't be written differs, so that the tick runs again rather than keep a wrong guess.
fn same<P: Serialize>(a: &P, b: &P) -> bool {
    match (serde_json::to_vec(a), serde_json::to_vec(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}
