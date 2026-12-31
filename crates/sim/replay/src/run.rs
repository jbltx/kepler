//! Records a run, and plays one again to compare its hashes.

use crate::diff::{Place, Value};
use crate::file::{Header, Origin, Replay, Snapshot, Timed};
use kepler_ecs::World;
use kepler_ecs::codec::CodecError;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::fmt;

/// A world with its systems, and the inputs that it takes.
pub trait Game {
    /// Tells the replays of this game from those of others.
    const NAME: &'static str;

    /// Something from outside the simulation, such as a button or an agent's call.
    type Input: Clone + fmt::Debug + Serialize + DeserializeOwned;
    /// An input that this game can't take. It changed nothing.
    type Error: fmt::Display;

    /// # Errors
    /// If the input can't be taken. A refusal that the rules of the game make, such as an effect
    /// that a tag blocks, is no error: it can change state.
    fn input(&mut self, input: &Self::Input) -> Result<(), Self::Error>;

    /// Runs one tick.
    ///
    /// # Errors
    /// If a system wrote a NaN or an infinity.
    fn tick(&mut self) -> Result<(), kepler_ecs::Error>;

    fn world(&self) -> &World;

    fn world_mut(&mut self) -> &mut World;

    /// Whether the game can go on from a state that was just loaded into its world. Other content may
    /// lack something that the state refers to.
    ///
    /// # Errors
    /// Says what is missing.
    fn check(&self) -> Result<(), String> {
        Ok(())
    }

    /// What the state holds, in a form that people and agents can read. It only helps to see how two
    /// states differ, so it needn't be complete.
    fn values(&self) -> BTreeMap<Place, Value> {
        BTreeMap::new()
    }
}

/// Plays a game and writes down what it needs to play it again.
pub struct Recorder<G: Game> {
    game: G,
    replay: Replay<G::Input>,
    every: u64,
    /// 0 keeps the whole run.
    keep: u64,
}

impl<G: Game> Recorder<G> {
    /// Takes a snapshot at each tick that is a multiple of `every`, tick 0 included. 0 takes none.
    pub fn new(game: G, header: Header, every: u64) -> Self {
        Self {
            game,
            replay: Replay {
                game: G::NAME.into(),
                header,
                origin: None,
                inputs: Vec::new(),
                snapshots: Vec::new(),
                hashes: Vec::new(),
            },
            every,
            keep: 0,
        }
    }

    /// Keeps only the newest ticks of the run, at least `ticks` of them, so that a run that goes on
    /// for days holds a bounded memory. Once a snapshot is `ticks` old, the run starts there: that
    /// state becomes its [`Origin`], and what came before goes. It can keep up to `every - 1` ticks
    /// more. 0 keeps the whole run, and so does a recorder that takes no snapshots.
    #[must_use]
    pub fn keep(mut self, ticks: u64) -> Self {
        self.keep = ticks;
        self
    }

    #[must_use]
    pub fn game(&self) -> &G {
        &self.game
    }

    /// The tick that the inputs go to.
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.replay.first() + self.replay.hashes.len() as u64
    }

    /// Gives the game an input at this tick.
    ///
    /// # Errors
    /// If the game refuses it. Then it isn't recorded.
    pub fn input(&mut self, input: G::Input) -> Result<(), G::Error> {
        self.game.input(&input)?;
        self.replay.inputs.push(Timed {
            tick: self.tick(),
            input,
        });
        Ok(())
    }

    /// Runs `ticks` ticks.
    ///
    /// # Errors
    /// If the state can't be saved, or a system wrote a NaN. The run can't go on then.
    pub fn advance(&mut self, ticks: u64) -> Result<(), kepler_ecs::Error> {
        for _ in 0..ticks {
            self.close()?;
            self.game.tick()?;
        }
        Ok(())
    }

    /// Goes on as `run` did after this tick: with its inputs, up to its last tick.
    ///
    /// # Errors
    /// If this game refuses one of the inputs, or can't run a tick.
    pub fn follow(&mut self, run: &Replay<G::Input>) -> Result<(), Diverged<G::Error>> {
        for tick in self.tick()..run.last() {
            self.advance(1)
                .map_err(|error| Diverged::State { tick, error })?;
            let tick = tick + 1;
            for input in run.inputs_at(tick) {
                self.input(input.clone())
                    .map_err(|error| Diverged::Input { tick, error })?;
            }
        }
        Ok(())
    }

    /// Ends the run at this tick.
    ///
    /// # Errors
    /// If the state can't be saved.
    pub fn finish(mut self) -> Result<(Replay<G::Input>, G), kepler_ecs::Error> {
        self.close()?;
        Ok((self.replay, self.game))
    }

    /// Takes the hash, and the snapshot if one is due, of the tick that ends now.
    fn close(&mut self) -> Result<(), kepler_ecs::Error> {
        let tick = self.tick();
        let world = self.game.world();
        if self.every > 0 && tick.is_multiple_of(self.every) {
            let bytes = world.save()?;
            self.replay.snapshots.push(Snapshot { tick, bytes });
        }
        self.replay.hashes.push(world.hash()?);
        self.cut(tick)
    }

    /// Starts the run at the newest snapshot that is [`keep`](Self::keep) ticks old, if that is
    /// later than where it starts now. `tick` is the one that just ended.
    fn cut(&mut self, tick: u64) -> Result<(), kepler_ecs::Error> {
        if self.keep == 0 {
            return Ok(());
        }
        let Some(old) = tick.checked_sub(self.keep) else {
            return Ok(());
        };
        let first = self.replay.first();
        let after = self.replay.snapshots.partition_point(|s| s.tick <= old);
        let Some(start) = after.checked_sub(1) else {
            return Ok(());
        };
        let at = self.replay.snapshots[start].tick;
        if at <= first {
            return Ok(());
        }
        // The run that is cut off was never written, but its id still tells one run from another.
        let run = self.replay.id().map_err(|error| kepler_ecs::Error::Codec {
            system: "unknown".into(),
            part: "the inputs of the run".into(),
            error,
        })?;
        let state = self
            .replay
            .snapshots
            .drain(..after)
            .next_back()
            .map(|snapshot| snapshot.bytes)
            .unwrap_or_default();
        // `drain` keeps the capacity, so a run that goes on allocates no more.
        let gone = usize::try_from(at - first).unwrap_or(usize::MAX);
        self.replay.hashes.drain(..gone);
        // The inputs of the new first tick are in its state.
        let inputs = self.replay.inputs.partition_point(|i| i.tick <= at);
        self.replay.inputs.drain(..inputs);
        self.replay.origin = Some(Origin {
            run,
            header: self.replay.header,
            tick: at,
            state,
        });
        Ok(())
    }
}

/// Where a replay didn't give the same run.
#[derive(Debug, PartialEq)]
pub enum Diverged<E> {
    /// The game refused a recorded input.
    Input { tick: u64, error: E },
    /// The state can't be saved or ticked.
    State { tick: u64, error: kepler_ecs::Error },
    /// The state has another hash than when it was recorded.
    Hash { tick: u64, recorded: u64, now: u64 },
    /// A snapshot doesn't load, or its state has another hash than the run at its tick.
    Snapshot { tick: u64, why: String },
    /// The run doesn't have this tick.
    NoTick { tick: u64, first: u64, last: u64 },
    /// An input can't be written down.
    Unwritable(CodecError),
}

impl<E: fmt::Display> fmt::Display for Diverged<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input { tick, error } => write!(f, "tick {tick}: an input was refused: {error}"),
            Self::State { tick, error } => write!(f, "tick {tick}: {error}"),
            Self::Hash {
                tick,
                recorded,
                now,
            } => write!(
                f,
                "tick {tick}: the state hash is {now:016x}, and it was {recorded:016x}"
            ),
            Self::Snapshot { tick, why } => write!(f, "tick {tick}: the snapshot {why}"),
            Self::NoTick { tick, first, last } => write!(
                f,
                "the run has no tick {tick}: it goes from tick {first} to {last}"
            ),
            Self::Unwritable(error) => write!(f, "the run can't be written: {error}"),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for Diverged<E> {}

/// Plays a replay on `game`, which must be in the state of tick 0, before any input. Each hash must
/// be the recorded one. Then each snapshot is loaded into a world from `fresh` and must have the hash
/// of its tick. Returns the game at the last tick. A branch first loads the state that it goes on from.
///
/// Call [`Replay::fits`] first: with other content, the first hash tells only that something differs.
///
/// # Errors
/// At the first tick that differs.
pub fn play<G: Game>(
    replay: &Replay<G::Input>,
    mut game: G,
    fresh: impl Fn() -> G,
) -> Result<G, Diverged<G::Error>> {
    watch(replay, &mut game, replay.last(), |_, _| ())?;
    for snapshot in &replay.snapshots {
        restore(replay, &mut fresh(), snapshot)?;
    }
    Ok(game)
}

/// Brings `game`, which must be fresh, to a tick of the replay, after the inputs of that tick. It
/// starts from the nearest snapshot, so it runs no tick before that. Each hash on the way must be the
/// recorded one.
///
/// Call [`Replay::fits`] first, as for [`play`].
///
/// # Errors
/// If the run doesn't have the tick, or differs from the recorded one.
pub fn seek<G: Game>(
    replay: &Replay<G::Input>,
    mut game: G,
    tick: u64,
) -> Result<G, Diverged<G::Error>> {
    let (first, last) = (replay.first(), replay.last());
    if !(first..=last).contains(&tick) {
        return Err(Diverged::NoTick { tick, first, last });
    }
    match replay.snapshot_before(tick) {
        Some(snapshot) => {
            restore(replay, &mut game, snapshot)?;
            go_on(replay, &mut game, snapshot.tick, tick, &mut |_, _| ())?;
        }
        None => watch(replay, &mut game, tick, |_, _| ())?,
    }
    Ok(game)
}

/// What just happened to a game that [`watch`] plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// It is in the state that the replay begins with.
    Begin,
    /// It took the input with this index.
    Input(usize),
    /// It ran a tick.
    Tick,
}

/// Plays a replay on a fresh game from its first tick up to `to`, and calls `see` after each step.
/// Each hash must be the recorded one, so `see` can't change the state.
pub(crate) fn watch<G: Game>(
    replay: &Replay<G::Input>,
    game: &mut G,
    to: u64,
    mut see: impl FnMut(&mut G, Step),
) -> Result<(), Diverged<G::Error>> {
    if let Some(origin) = &replay.origin {
        load(game, origin.tick, &origin.state)?;
    }
    see(game, Step::Begin);
    enter(replay, game, replay.first(), &mut see)?;
    go_on(replay, game, replay.first(), to, &mut see)
}

/// Runs the ticks after `from`, up to `to`.
fn go_on<G: Game>(
    replay: &Replay<G::Input>,
    game: &mut G,
    from: u64,
    to: u64,
    see: &mut impl FnMut(&mut G, Step),
) -> Result<(), Diverged<G::Error>> {
    for tick in from..to {
        game.tick()
            .map_err(|error| Diverged::State { tick, error })?;
        see(game, Step::Tick);
        enter(replay, game, tick + 1, see)?;
    }
    Ok(())
}

/// Gives the game the inputs of a tick. Then its hash must be the recorded one.
fn enter<G: Game>(
    replay: &Replay<G::Input>,
    game: &mut G,
    tick: u64,
    see: &mut impl FnMut(&mut G, Step),
) -> Result<(), Diverged<G::Error>> {
    let first = replay.inputs.partition_point(|i| i.tick < tick);
    for (index, input) in (first..).zip(replay.inputs_at(tick)) {
        game.input(input)
            .map_err(|error| Diverged::Input { tick, error })?;
        see(game, Step::Input(index));
    }
    let now = hash(game, tick)?;
    match replay.hash_at(tick) {
        Some(recorded) if recorded != now => Err(Diverged::Hash {
            tick,
            recorded,
            now,
        }),
        _ => Ok(()),
    }
}

fn hash<G: Game>(game: &G, tick: u64) -> Result<u64, Diverged<G::Error>> {
    let hash = game.world().hash();
    hash.map_err(|error| Diverged::State { tick, error })
}

/// Loads a snapshot of a replay. It must have the hash of its tick.
fn restore<G: Game>(
    replay: &Replay<G::Input>,
    game: &mut G,
    snapshot: &Snapshot,
) -> Result<(), Diverged<G::Error>> {
    let tick = snapshot.tick;
    let wrong = |why| Diverged::Snapshot { tick, why };
    load(game, tick, &snapshot.bytes)?;
    let now = hash(game, tick)?;
    match replay.hash_at(tick) {
        Some(recorded) if recorded == now => Ok(()),
        Some(recorded) => Err(wrong(format!(
            "has hash {now:016x}, and the run had {recorded:016x}"
        ))),
        None => Err(wrong("comes after the last tick".into())),
    }
}

/// Loads a state that the game can go on from.
fn load<G: Game>(game: &mut G, tick: u64, state: &[u8]) -> Result<(), Diverged<G::Error>> {
    let wrong = |why| Diverged::Snapshot { tick, why };
    game.world_mut()
        .load(state)
        .map_err(|e| wrong(format!("doesn't load: {e}")))?;
    let found = game.world().tick();
    if found != tick {
        return Err(wrong(format!("is one of tick {found}")));
    }
    game.check()
        .map_err(|why| wrong(format!("doesn't fit: {why}")))
}

/// A tick of a run from which others go on. To start one costs a load of the state, however many
/// ticks came before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fork {
    origin: Origin,
}

impl Fork {
    /// Goes to a tick of `replay` with [`seek`], and keeps its state. `game` must be fresh, with the
    /// content of the replay.
    ///
    /// # Errors
    /// As [`seek`].
    pub fn new<G: Game>(
        replay: &Replay<G::Input>,
        game: G,
        tick: u64,
    ) -> Result<Self, Diverged<G::Error>> {
        let game = seek(replay, game, tick)?;
        let state = game
            .world()
            .save()
            .map_err(|error| Diverged::State { tick, error })?;
        Ok(Self {
            origin: Origin {
                run: replay.id().map_err(Diverged::Unwritable)?,
                header: replay.header,
                tick,
                state,
            },
        })
    }

    #[must_use]
    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    /// Starts a run from here. `game` must be fresh. It may have other content than the run before:
    /// then `header` says which. `every` as in [`Recorder::new`].
    ///
    /// The inputs that the run before had at this tick are in the state. The new ones come after them.
    ///
    /// # Errors
    /// If the content of `game` lacks something that the state refers to.
    pub fn start<G: Game>(
        &self,
        mut game: G,
        header: Header,
        every: u64,
    ) -> Result<Recorder<G>, Diverged<G::Error>> {
        load(&mut game, self.origin.tick, &self.origin.state)?;
        let mut recorder = Recorder::new(game, header, every);
        recorder.replay.origin = Some(self.origin.clone());
        Ok(recorder)
    }
}
