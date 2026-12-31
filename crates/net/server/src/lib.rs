//! The authoritative server of M3: it runs a game at a fixed tick on its clients' inputs, and sends
//! each client its snapshot as a delta against the last one that client kept.
//!
//! Clients send inputs, never state. Each input names the tick it is for. The [`Host`] takes it if
//! it fits the window around the tick that runs next, decodes into the game's own input type,
//! which refuses anything outside the action set, and asks the game's [`Rules`] whether that player
//! may send it. The game itself then checks it at its tick, as it checks any input: for an ability,
//! that is UGAS's activation checks on the authority.
//!
//! Like `kepler-wire`, the host does no I/O and reads no clock: the caller passes a [`Transport`]
//! and the time. Tests run it through `kepler-netsim`, a real server through the sockets of
//! `kepler-wire`.
//!
//! ```text
//! each tick, at its time:
//!     host.receive(player, link, now)   for each connection: joins, inputs, acknowledgements
//!     host.tick(now)                    the inputs due, one tick of the game, a new snapshot
//!     host.send(player, link)           for each player: a delta against what it kept
//! ```
//!
//! The run is recorded as a `kepler-replay` run, so the server's replay gives its hashes again. It
//! keeps the last [`Config::keep`] ticks of it, so that a host that runs for days doesn't grow.
//!
//! A game with instant hits turns on lag compensation with [`Host::compensate`]: the host then
//! judges each shot against the bodies as the shooter saw them (see [`rewind`]), and the game takes
//! the shot with that judgement in it, which the replay records.

pub mod rewind;

use kepler_delta::Encoder;
use kepler_replay::{Game, Header, Recorder, Replay};
use kepler_wire::{Event, Refusal, Server};
use std::collections::BTreeMap;
use std::fmt;

pub use kepler_wire::{Player, Time, Transport};
pub use rewind::{Body, Hit, Judged, Rewind, Shot};

/// How the host runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// The length of one tick, in microseconds.
    pub tick_micros: u32,
    /// The most players that may join at once.
    pub most_players: usize,
    /// How many ticks late an input may come. It then goes in at the next tick that runs, which the
    /// client's prediction corrects. Later ones are refused.
    pub late: u64,
    /// How many ticks ahead of the next tick an input may come. Later ones are refused, so that a
    /// client can't fill the server's memory.
    pub early: u64,
    /// The most inputs that one player may give one tick.
    pub inputs_per_tick: usize,
    /// How many ticks of the run the host keeps for its replay, at least. It takes a snapshot each
    /// eighth of that, and the replay starts at the newest one that is old enough, so the memory
    /// stays flat however long the host runs. 0 keeps the whole run, and the memory then grows
    /// with each tick.
    pub keep: u64,
}

impl Config {
    /// 60 ticks a second, 8 players, inputs up to 10 ticks late and 2 seconds early, 8 per tick, and
    /// a replay of the last minute.
    pub const DEFAULT: Config = Config {
        tick_micros: 16_667,
        most_players: 8,
        late: 10,
        early: 120,
        inputs_per_tick: 8,
        keep: 3600,
    };
}

impl Default for Config {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// What a game allows each player beyond what its action set allows, such as driving only its own
/// character.
pub trait Rules<I> {
    /// Whether `player` may send `input`.
    fn allows(&self, player: Player, input: &I) -> bool;
}

/// Every player may send every input of the action set.
#[derive(Clone, Copy, Debug, Default)]
pub struct Anyone;

impl<I> Rules<I> for Anyone {
    fn allows(&self, _: Player, _: &I) -> bool {
        true
    }
}

impl<I, F: Fn(Player, &I) -> bool> Rules<I> for F {
    fn allows(&self, player: Player, input: &I) -> bool {
        self(player, input)
    }
}

/// What a game with instant hits tells the host, for lag compensation.
pub trait Hits<G: Game> {
    /// Puts the bodies that a shot can hit now in `bodies`, which is empty.
    fn bodies(&self, game: &G, bodies: &mut Vec<Body>);

    /// The shot that an input fires, if it fires one.
    fn shot(&self, input: &G::Input) -> Option<Shot>;

    /// The input that the game takes for a shot, with the host's judgement in it.
    fn judged(&self, input: G::Input, judged: &Judged) -> G::Input;
}

/// The host's side of lag compensation.
struct Compensation<G: Game> {
    /// `Send`, so that a host of a `Send` game, input and rules can move to a server thread.
    hits: Box<dyn Hits<G> + Send>,
    rewind: Rewind,
    scratch: Vec<Body>,
}

impl<G: Game> Compensation<G> {
    fn save(&mut self, game: &G) {
        self.scratch.clear();
        self.hits.bodies(game, &mut self.scratch);
        self.rewind
            .save(game.world().tick(), self.scratch.drain(..));
    }

    fn judge(&self, input: G::Input) -> G::Input {
        let judged = self
            .hits
            .shot(&input)
            .and_then(|shot| self.rewind.cast(&shot));
        match judged {
            Some(judged) => self.hits.judged(input, &judged),
            None => input,
        }
    }
}

/// Why the host refused an input. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The bytes aren't an input of this game's action set.
    NotAnInput(String),
    /// The game's [`Rules`] don't let this player send it.
    NotAllowed,
    /// For a tick more than [`Config::late`] ticks before the next one.
    TooLate { tick: u64, next: u64 },
    /// For a tick more than [`Config::early`] ticks after the next one.
    TooEarly { tick: u64, next: u64 },
    /// The player gave this tick [`Config::inputs_per_tick`] inputs already.
    TooMany { tick: u64 },
    /// The game refused it at its tick.
    Game(String),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::NotAnInput(why) => write!(f, "not an input of this game: {why}"),
            Refused::NotAllowed => write!(f, "an input that this player may not send"),
            Refused::TooLate { tick, next } => {
                write!(f, "an input for tick {tick}, too late for tick {next}")
            }
            Refused::TooEarly { tick, next } => {
                write!(f, "an input for tick {tick}, too early: the next is {next}")
            }
            Refused::TooMany { tick } => write!(f, "too many inputs for tick {tick}"),
            Refused::Game(why) => write!(f, "the game refused it: {why}"),
        }
    }
}

/// What happened with a player, for the caller to log or act on, such as closing a connection
/// that sends too much that is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    /// The player joined, and gets the whole snapshot first.
    Joined,
    /// The player was refused, and told why. Close its connection.
    Refused(Refusal),
    /// An input for `tick` goes in at tick `at`, later if it came late.
    Queued { tick: u64, at: u64 },
    /// An input was refused.
    Input { tick: u64, refused: Refused },
    /// Something for the game that the player sent reliably.
    Reliable(Vec<u8>),
    /// A message that the wire dropped, and why.
    Dropped(kepler_wire::Error),
}

/// What went wrong. The host can't go on after [`Error::Game`].
#[derive(Debug)]
pub enum Error {
    /// A connection or a message.
    Wire(kepler_wire::Error),
    /// The game's state can't be saved, or a system wrote a NaN.
    Game(kepler_ecs::Error),
    /// The game's snapshot isn't one that `kepler-delta` reads.
    Delta(kepler_delta::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Wire(e) => write!(f, "the wire: {e}"),
            Error::Game(e) => write!(f, "the game: {e}"),
            Error::Delta(e) => write!(f, "the snapshot: {e}"),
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

impl From<kepler_delta::Error> for Error {
    fn from(e: kepler_delta::Error) -> Self {
        Error::Delta(e)
    }
}

/// An input that waits for its tick.
struct Queued<I> {
    player: Player,
    tick: u64,
    input: I,
}

/// The server of one game.
pub struct Host<G: Game, R = Anyone> {
    config: Config,
    rules: R,
    wire: Server,
    run: Recorder<G>,
    encoder: Encoder,
    /// By the tick they go in at, each in the order it came.
    queued: BTreeMap<u64, Vec<Queued<G::Input>>>,
    compensation: Option<Compensation<G>>,
}

impl<G: Game> Host<G> {
    /// A host whose players may send every input of the game's action set.
    ///
    /// # Errors
    /// As [`Host::with_rules`].
    pub fn new(game: G, header: Header, config: Config) -> Result<Self, Error> {
        Self::with_rules(game, header, config, Anyone)
    }
}

impl<G: Game, R: Rules<G::Input>> Host<G, R> {
    /// A host that runs `game` from its state now, which must be that of the run's first tick.
    ///
    /// # Errors
    /// If the game's state can't be saved, or isn't a snapshot of `kepler-ecs`.
    pub fn with_rules(game: G, header: Header, config: Config, rules: R) -> Result<Self, Error> {
        let encoder = Encoder::new(game.world().save()?)?;
        let wire = Server::new(config.tick_micros, config.most_players);
        Ok(Host {
            config,
            rules,
            wire,
            run: Recorder::new(game, header, config.keep.div_ceil(8)).keep(config.keep),
            encoder,
            queued: BTreeMap::new(),
            compensation: None,
        })
    }

    /// Turns on lag compensation: from now on the host keeps the bodies of the last `limit` ticks,
    /// such as 12 for 200 ms at 60 ticks a second, and judges each shot of a player against them
    /// before the game takes it. A shot from further back is judged at the limit.
    #[must_use]
    pub fn compensate(mut self, hits: impl Hits<G> + Send + 'static, limit: u64) -> Self {
        let mut compensation = Compensation {
            hits: Box::new(hits),
            rewind: Rewind::new(limit),
            scratch: Vec::new(),
        };
        compensation.save(self.run.game());
        self.compensation = Some(compensation);
        self
    }

    /// The bodies of the last ticks, if lag compensation is on. Its casts read them only.
    #[must_use]
    pub fn rewind(&self) -> Option<&Rewind> {
        self.compensation.as_ref().map(|c| &c.rewind)
    }

    /// A new connection, before its hello.
    pub fn connect(&mut self) -> Player {
        self.wire.connect()
    }

    /// Forgets a connection that closed, and the inputs of it that wait.
    pub fn disconnect(&mut self, player: Player) {
        self.wire.disconnect(player);
        for inputs in self.queued.values_mut() {
            inputs.retain(|queued| queued.player != player);
        }
        self.queued.retain(|_, inputs| !inputs.is_empty());
    }

    /// Gives the game an input of the host's own at the next tick, before those of the players,
    /// and records it in the run. The rules don't judge it: no player sent it. For what nobody can
    /// send any more, such as letting go of the keys of a player that left.
    ///
    /// # Errors
    /// If the game refuses it. Then it isn't recorded.
    pub fn input(&mut self, input: G::Input) -> Result<(), G::Error> {
        self.run.input(input)
    }

    /// The players that joined.
    pub fn players(&self) -> impl Iterator<Item = Player> + '_ {
        self.wire.players()
    }

    /// The tick that inputs go to now: the next one that runs.
    #[must_use]
    pub fn next(&self) -> u64 {
        self.run.tick()
    }

    #[must_use]
    pub fn game(&self) -> &G {
        self.run.game()
    }

    /// The newest snapshot that the player kept.
    #[must_use]
    pub fn acked(&self, player: Player) -> Option<u64> {
        self.wire.acked(player)
    }

    /// Reads what arrived from a player: it joins, and its inputs wait for their ticks.
    ///
    /// # Errors
    /// [`kepler_wire::Error::NoPlayer`] if the player isn't connected.
    pub fn receive(
        &mut self,
        player: Player,
        transport: &mut impl Transport,
        now: Time,
    ) -> Result<Vec<Note>, Error> {
        if self.next() == 0 {
            // Until the first tick runs, tick zero is now on the caller's clock. A welcome that
            // paired tick zero with time 0 would make a client count the clock's origin as ticks.
            self.wire.ticked(0, now);
        }
        let events = self.wire.receive(player, transport, now)?;
        let notes = events
            .into_iter()
            .map(|event| match event {
                Event::Joined => Note::Joined,
                Event::Refused(refusal) => Note::Refused(refusal),
                Event::Input(input) => {
                    let tick = input.tick;
                    match self.queue(player, tick, &input.bytes) {
                        Ok(at) => Note::Queued { tick, at },
                        Err(refused) => Note::Input { tick, refused },
                    }
                }
                Event::Reliable(bytes) => Note::Reliable(bytes),
                Event::Dropped(e) => Note::Dropped(e),
            })
            .collect();
        Ok(notes)
    }

    /// Checks an input against the window, the action set and the rules, and keeps it for its tick.
    fn queue(&mut self, player: Player, tick: u64, bytes: &[u8]) -> Result<u64, Refused> {
        let next = self.next();
        if tick.saturating_add(self.config.late) < next {
            return Err(Refused::TooLate { tick, next });
        }
        if tick > next.saturating_add(self.config.early) {
            return Err(Refused::TooEarly { tick, next });
        }
        let at = tick.max(next);
        let input: G::Input =
            serde_json::from_slice(bytes).map_err(|e| Refused::NotAnInput(e.to_string()))?;
        if !self.rules.allows(player, &input) {
            return Err(Refused::NotAllowed);
        }
        let waiting = self.queued.entry(at).or_default();
        if waiting.iter().filter(|q| q.player == player).count() >= self.config.inputs_per_tick {
            return Err(Refused::TooMany { tick });
        }
        waiting.push(Queued {
            player,
            tick,
            input,
        });
        Ok(at)
    }

    /// Gives the game the inputs of the next tick, by player and then in the order they came, runs
    /// the tick, and keeps its snapshot for the deltas. Returns the inputs that the game refused.
    ///
    /// # Errors
    /// If a system wrote a NaN, or the state can't be saved. The host can't go on.
    pub fn tick(&mut self, now: Time) -> Result<Vec<(Player, Note)>, Error> {
        let next = self.next();
        let mut inputs = self.queued.remove(&next).unwrap_or_default();
        // A stable sort: each player's inputs stay in the order it made them.
        inputs.sort_by_key(|queued| queued.player);
        let mut refused = vec![];
        for Queued {
            player,
            tick,
            input,
        } in inputs
        {
            let input = match &self.compensation {
                Some(compensation) => compensation.judge(input),
                None => input,
            };
            if let Err(e) = self.run.input(input) {
                let refused_input = Refused::Game(e.to_string());
                refused.push((
                    player,
                    Note::Input {
                        tick,
                        refused: refused_input,
                    },
                ));
            }
        }
        self.run.advance(1)?;
        if let Some(compensation) = &mut self.compensation {
            compensation.save(self.run.game());
        }
        self.encoder.push(self.run.game().world().save()?)?;
        self.wire.ticked(self.next(), now);
        Ok(refused)
    }

    /// Sends a player the newest snapshot, as a delta against the newest one it kept, or whole if
    /// it kept none that the host still has, such as a player that just joined.
    ///
    /// # Errors
    /// [`kepler_wire::Error::NotJoined`] before it joined, or if the transport refuses.
    pub fn send(&self, player: Player, transport: &mut impl Transport) -> Result<(), Error> {
        Ok(self.wire.send_snapshot(player, transport, &self.encoder)?)
    }

    /// Sends a player something for the game that must arrive.
    ///
    /// # Errors
    /// As [`Host::send`].
    pub fn send_reliable(
        &self,
        player: Player,
        transport: &mut impl Transport,
        bytes: Vec<u8>,
    ) -> Result<(), Error> {
        Ok(self.wire.send_reliable(player, transport, bytes)?)
    }

    /// Ends the run: its replay, with the inputs the game took at the tick it took them, and the
    /// game. The replay holds the last [`Config::keep`] ticks or more, from a snapshot on.
    ///
    /// # Errors
    /// If the state can't be saved.
    pub fn finish(self) -> Result<(Replay<G::Input>, G), Error> {
        Ok(self.run.finish()?)
    }
}
