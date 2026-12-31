//! The client of M3: it runs the game ahead of the server with its own inputs, so the player's
//! character answers at once, and corrects itself from the server's snapshots.
//!
//! The [`Predictor`] keeps the game at the tick that the server runs when an input sent now arrives
//! there, plus a [margin](Config::margin) for jitter and a lost datagram. Each input goes to that
//! tick, to the server and into the client's own run. The hash of each tick it predicted is kept
//! until the server's snapshot of that tick arrives:
//!
//! - The same hash: the prediction was right, and nothing happens.
//! - Another: the client loads the server's snapshot and runs its own inputs of the ticks after it
//!   again. What the server refused, or took later than its tick, is then gone, and so is what the
//!   client predicted of the others.
//!
//! The game's state is the server's, bit for bit, once each snapshot arrives. Only what is shown
//! differs: a correction moves the client's own character, which a player would see jump. So the
//! [`Predictor`] shows it where it was, and moves it to where it is a [step](Smoothing::step) a
//! frame at most.
//!
//! Like `kepler-wire`, the predictor does no I/O and reads no clock: the caller passes a
//! [`Transport`] and the time.
//!
//! ```text
//! each frame, at its time:
//!     predictor.receive(link, now)      the newest snapshot: confirmed, or restored and run again
//!     predictor.input(input)            for the tick that runs next
//!     predictor.advance(now)            the game up to the server's tick and the lead
//!     predictor.send(link, now)         the inputs that the server doesn't have yet
//!     predictor.shown()                 where to draw the client's own character
//! ```

mod smooth;

use kepler_replay::Game;
use kepler_wire::{Client, ClientEvent, Refusal, Welcome};
use std::collections::BTreeMap;
use std::fmt;
use xxhash_rust::xxh3::xxh3_64;

pub use kepler_wire::{Time, Transport};
pub use smooth::{Delayed, Offset, Smoothing};

/// How the predictor runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    /// How many ticks the client runs ahead beyond the half of the round trip, so that an input
    /// arrives before its tick despite jitter or a lost datagram, which the next frame sends again.
    pub margin: u64,
    /// The most ticks that the client runs past the newest snapshot. Past them it waits: the server
    /// is gone, or far behind.
    pub window: u64,
    /// The most ticks that one frame runs, so that a client that fell behind catches up over a few
    /// frames rather than in one long one.
    pub most_ticks: u64,
    pub smoothing: Smoothing,
}

impl Config {
    /// 3 ticks of margin, 2 seconds of window at 60 ticks a second, 4 ticks a frame at most.
    pub const DEFAULT: Config = Config {
        margin: 3,
        window: 120,
        most_ticks: 4,
        smoothing: Smoothing::DEFAULT,
    };
}

impl Default for Config {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// What the server's messages meant.
#[derive(Debug)]
pub enum Event {
    /// The server took the client.
    Welcome(Welcome),
    /// The server refused the client.
    Refused(Refusal),
    /// The server's snapshot of this tick is what the client predicted.
    Confirmed { tick: u64 },
    /// It isn't: the client loaded it and ran this many of its ticks again.
    Corrected { tick: u64, replayed: u64 },
    /// The client had predicted nothing for this tick, such as before the first snapshot or after
    /// it fell behind. It loaded it.
    Loaded { tick: u64 },
    /// Something for the game that the server sent reliably.
    Reliable(Vec<u8>),
    /// A message that was dropped, and why.
    Dropped(kepler_wire::Error),
}

/// What went wrong.
#[derive(Debug)]
pub enum Error {
    /// A connection or a message.
    Wire(kepler_wire::Error),
    /// The game's state can't be saved, or a system wrote a NaN. The predictor can't go on.
    Game(kepler_ecs::Error),
    /// The server's state doesn't fit the client's game, such as other content.
    Unfit(String),
    /// An input that can't be encoded.
    Encode(String),
    /// No snapshot arrived yet, so the client doesn't know which tick an input goes to.
    NotReady,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Wire(e) => write!(f, "the wire: {e}"),
            Error::Game(e) => write!(f, "the game: {e}"),
            Error::Unfit(why) => write!(f, "the server's state doesn't fit this game: {why}"),
            Error::Encode(why) => write!(f, "an input that can't be encoded: {why}"),
            Error::NotReady => write!(f, "no snapshot from the server yet"),
        }
    }
}

impl std::error::Error for Error {}

impl From<kepler_wire::Error> for Error {
    fn from(e: kepler_wire::Error) -> Self {
        Error::Wire(e)
    }
}

impl From<kepler_ecs::Error> for Error {
    fn from(e: kepler_ecs::Error) -> Self {
        Error::Game(e)
    }
}

/// The hash of the state in the bytes of `World::save`, if they hash to it. A delta that was
/// damaged on the way can rebuild bytes that don't. A client that predicts compares it with its own
/// hash of that tick, without loading the bytes.
#[must_use]
pub fn snapshot_hash(snapshot: &[u8]) -> Option<u64> {
    let (header, body) = snapshot.split_at_checked(16)?;
    let hash = u64::from_le_bytes(header[8..].try_into().expect("8 bytes"));
    (xxh3_64(body) == hash).then_some(hash)
}

/// Where the client's own character is in a game, for the [`Smoothing`] of corrections.
pub type Focus<G> = fn(&G) -> Option<[f32; 3]>;

/// A client that predicts.
pub struct Predictor<G: Game> {
    config: Config,
    wire: Client,
    game: G,
    focus: Option<Focus<G>>,
    offset: Offset,
    /// The newest snapshot of the server.
    confirmed: Option<u64>,
    /// The client's own inputs, by the tick they go in at, from the confirmed one on.
    inputs: BTreeMap<u64, Vec<G::Input>>,
    /// The hash of each tick that the client ran, from the confirmed one on.
    predicted: BTreeMap<u64, u64>,
}

impl<G: Game> Predictor<G> {
    /// A client of a server that runs `game`. Its state is that of the first snapshot, which
    /// replaces it.
    pub fn new(game: G, config: Config) -> Self {
        Predictor {
            config,
            wire: Client::new(),
            game,
            focus: None,
            offset: Offset::default(),
            confirmed: None,
            inputs: BTreeMap::new(),
            predicted: BTreeMap::new(),
        }
    }

    /// Smooths the corrections of the character that `focus` finds.
    #[must_use]
    pub fn with_focus(mut self, focus: Focus<G>) -> Self {
        self.focus = Some(focus);
        self
    }

    /// Says hello. The answer comes through [`receive`](Predictor::receive).
    ///
    /// # Errors
    /// If the transport refuses.
    pub fn join(&mut self, transport: &mut impl Transport, now: Time) -> Result<(), Error> {
        Ok(self.wire.join(transport, now)?)
    }

    /// The game, at the tick the client predicted up to.
    #[must_use]
    pub fn game(&self) -> &G {
        &self.game
    }

    /// The connection.
    #[must_use]
    pub fn wire(&self) -> &Client {
        &self.wire
    }

    /// The tick that runs next, which inputs go to.
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.game.world().tick()
    }

    /// The tick of the newest snapshot of the server.
    #[must_use]
    pub fn confirmed(&self) -> Option<u64> {
        self.confirmed
    }

    /// Where the predicted game has the client's own character.
    #[must_use]
    pub fn predicted(&self) -> Option<[f32; 3]> {
        self.focus.and_then(|focus| focus(&self.game))
    }

    /// Where to show the client's own character: where it is predicted, and what is left of the
    /// corrections.
    #[must_use]
    pub fn shown(&self) -> Option<[f32; 3]> {
        self.predicted().map(|position| self.offset.shown(position))
    }

    /// How far the shown character is from the predicted one.
    #[must_use]
    pub fn correcting(&self) -> f32 {
        self.offset.length()
    }

    /// How many ticks ahead of the server the client runs: half the round trip and the margin.
    #[must_use]
    pub fn lead(&self) -> Option<u64> {
        let clock = self.wire.clock()?;
        let tick = u64::from(clock.tick_micros());
        Some((clock.round_trip() / 2).div_ceil(tick) + self.config.margin)
    }

    /// Reads what arrived from the server. Of the snapshots, only the newest counts: it is
    /// confirmed, or loaded and the client's inputs since run again.
    ///
    /// # Errors
    /// If the game can't run the ticks again, the server's state doesn't fit it, or the transport
    /// refuses the acknowledgement.
    pub fn receive(
        &mut self,
        transport: &mut impl Transport,
        now: Time,
    ) -> Result<Vec<Event>, Error> {
        let mut events = vec![];
        let mut snapshots = vec![];
        for event in self.wire.receive(transport, now) {
            match event {
                ClientEvent::Welcome(welcome) => events.push(Event::Welcome(welcome)),
                ClientEvent::Refused(refusal) => events.push(Event::Refused(refusal)),
                ClientEvent::Snapshot(rebuilt) => snapshots.push(rebuilt),
                ClientEvent::Reliable(bytes) => events.push(Event::Reliable(bytes)),
                ClientEvent::Dropped(e) => events.push(Event::Dropped(e)),
            }
        }
        // The wire drops only what is older than the snapshot kept, so one frame may bring a newer
        // snapshot before an older one.
        if let Some(rebuilt) = snapshots.into_iter().max_by_key(|r| r.tick()) {
            let snapshot = rebuilt.snapshot();
            let tick = rebuilt.tick();
            let hash = snapshot_hash(snapshot);
            let event = if hash.is_some() && self.predicted.get(&tick) == hash.as_ref() {
                Event::Confirmed { tick }
            } else {
                // Before the first snapshot the game holds only placeholders: nothing to smooth.
                let before = self.confirmed.and_then(|_| self.predicted());
                let to = self.tick();
                if self.game.world_mut().load(snapshot).is_err() {
                    // The world is unchanged. The next snapshot comes whole or against another.
                    events.push(Event::Dropped(kepler_wire::Error::Damaged(
                        "a snapshot that doesn't load",
                    )));
                    return Ok(events);
                }
                self.game.check().map_err(Error::Unfit)?;
                self.predicted.clear();
                self.predicted.insert(tick, self.game.world().hash()?);
                self.confirmed = Some(tick);
                let mut replayed = 0;
                while self.tick() < to {
                    self.run_tick()?;
                    replayed += 1;
                }
                if let (Some(before), Some(after)) = (before, self.predicted()) {
                    self.offset.correct(&self.config.smoothing, before, after);
                }
                if tick >= to {
                    Event::Loaded { tick }
                } else {
                    Event::Corrected { tick, replayed }
                }
            };
            self.confirmed = Some(tick);
            self.inputs = self.inputs.split_off(&tick);
            self.predicted = self.predicted.split_off(&tick);
            self.wire.keep(transport, rebuilt)?;
            events.push(event);
        }
        Ok(events)
    }

    /// An input of the client's own, for the tick that runs next. The server gets it with
    /// [`send`](Predictor::send), and checks it: if it refuses it, a correction takes it away.
    ///
    /// # Errors
    /// [`Error::NotReady`] before the first snapshot, [`Error::Encode`] if it can't be encoded,
    /// and as [`kepler_wire::Client::input`].
    pub fn input(&mut self, input: G::Input) -> Result<u64, Error> {
        if self.confirmed.is_none() {
            return Err(Error::NotReady);
        }
        let tick = self.tick();
        let bytes = serde_json::to_vec(&input).map_err(|e| Error::Encode(e.to_string()))?;
        self.wire.input(tick, bytes)?;
        self.inputs.entry(tick).or_default().push(input);
        Ok(tick)
    }

    /// Runs the game up to the tick that inputs sent now arrive in time for, at most
    /// [`Config::most_ticks`] of them and none past the [`Config::window`]. Then shows a frame of
    /// the corrections. Returns how many ticks ran.
    ///
    /// # Errors
    /// If a system wrote a NaN, or the state can't be hashed.
    pub fn advance(&mut self, now: Time) -> Result<u64, Error> {
        let (Some(confirmed), Some(lead), Some(clock)) =
            (self.confirmed, self.lead(), self.wire.clock())
        else {
            return Ok(0);
        };
        let target = clock
            .server_tick(now)
            .saturating_add(lead)
            .min(confirmed.saturating_add(self.config.window));
        let mut ran = 0;
        while self.tick() < target && ran < self.config.most_ticks {
            self.run_tick()?;
            ran += 1;
        }
        self.offset.frame(&self.config.smoothing);
        Ok(ran)
    }

    /// Sends the inputs that the server doesn't have yet, and a ping now and then. Before the
    /// welcome there is nothing to send.
    ///
    /// # Errors
    /// If the transport refuses.
    pub fn send(&mut self, transport: &mut impl Transport, now: Time) -> Result<(), Error> {
        if self.wire.welcome().is_none() {
            return Ok(());
        }
        Ok(self.wire.send(transport, now)?)
    }

    /// One tick with the client's inputs for it, and its hash.
    fn run_tick(&mut self) -> Result<(), Error> {
        let tick = self.tick();
        for input in self.inputs.get(&tick).into_iter().flatten() {
            // The game refuses what the server refuses too, so the prediction stays right.
            let _ = self.game.input(input);
        }
        self.game.tick()?;
        self.predicted.insert(tick + 1, self.game.world().hash()?);
        Ok(())
    }
}
