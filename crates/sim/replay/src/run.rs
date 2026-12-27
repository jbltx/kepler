//! Records a run, and plays one again to compare its hashes.

use crate::file::{Header, Replay, Snapshot, Timed};
use kepler_ecs::World;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fmt;

/// A world with its systems, and the inputs that it takes.
pub trait Game {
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
}

/// Plays a game and writes down what it needs to play it again.
pub struct Recorder<G: Game> {
    game: G,
    replay: Replay<G::Input>,
    every: u64,
}

impl<G: Game> Recorder<G> {
    /// Takes a snapshot at each tick that is a multiple of `every`, tick 0 included. 0 takes none.
    pub fn new(game: G, header: Header, every: u64) -> Self {
        Self {
            game,
            replay: Replay {
                header,
                inputs: Vec::new(),
                snapshots: Vec::new(),
                hashes: Vec::new(),
            },
            every,
        }
    }

    #[must_use]
    pub fn game(&self) -> &G {
        &self.game
    }

    /// The tick that the inputs go to.
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.replay.hashes.len() as u64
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
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for Diverged<E> {}

/// Plays a replay on `game`, which must be in the state of tick 0, before any input. Each hash must
/// be the recorded one. Then each snapshot is loaded into a world from `fresh` and must have the hash
/// of its tick. Returns the game at the last tick.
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
    let last = replay.ticks();
    for (tick, &recorded) in (0..).zip(&replay.hashes) {
        for input in replay.inputs_at(tick) {
            game.input(input)
                .map_err(|error| Diverged::Input { tick, error })?;
        }
        let now = game
            .world()
            .hash()
            .map_err(|error| Diverged::State { tick, error })?;
        if now != recorded {
            return Err(Diverged::Hash {
                tick,
                recorded,
                now,
            });
        }
        if tick < last {
            game.tick()
                .map_err(|error| Diverged::State { tick, error })?;
        }
    }
    for snapshot in &replay.snapshots {
        let tick = snapshot.tick;
        let mut other = fresh();
        let world = other.world_mut();
        let now = world
            .load(&snapshot.bytes)
            .and_then(|()| world.hash())
            .map_err(|e| Diverged::Snapshot {
                tick,
                why: format!("doesn't load: {e}"),
            })?;
        let recorded = usize::try_from(tick)
            .ok()
            .and_then(|t| replay.hashes.get(t).copied());
        match recorded {
            Some(recorded) if recorded == now => {}
            Some(recorded) => {
                return Err(Diverged::Snapshot {
                    tick,
                    why: format!("has hash {now:016x}, and the run had {recorded:016x}"),
                });
            }
            None => {
                return Err(Diverged::Snapshot {
                    tick,
                    why: "comes after the last tick".into(),
                });
            }
        }
    }
    Ok(game)
}
