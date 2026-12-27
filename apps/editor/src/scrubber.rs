//! Goes to any tick of a recorded run. To go back, it restores a snapshot and runs the ticks after
//! it, so every way to a tick gives the same state.

use kepler_replay::{Diverged, Game, Replay, seek};
use std::collections::BTreeMap;

/// Ticks between two snapshots, as long as they fit into the memory.
const EVERY: u64 = 10;
/// Loading a snapshot takes about as long as one or two ticks.
const LOAD: u64 = 2;

/// Snapshots of some ticks, the first one always included. When they need too much memory, every second one
/// goes.
pub struct Snapshots {
    at: BTreeMap<u64, Vec<u8>>,
    /// The tick that the run begins with. 0, unless it's a branch.
    first: u64,
    every: u64,
    bytes: usize,
    limit: usize,
}

impl Snapshots {
    /// `limit` is in bytes. Only the snapshot of the first tick may be larger than that.
    pub fn new(limit: usize) -> Self {
        Self {
            at: BTreeMap::new(),
            first: 0,
            every: EVERY,
            bytes: 0,
            limit,
        }
    }

    /// Keeps the state of this tick, if one is due. The first call must be at the first tick.
    pub fn offer(&mut self, world: &kepler_ecs::World) -> Result<(), kepler_ecs::Error> {
        let tick = world.tick();
        if self.at.is_empty() {
            self.first = tick;
        }
        let first = self.first;
        if !(tick - first).is_multiple_of(self.every) || self.at.contains_key(&tick) {
            return Ok(());
        }
        let bytes = world.save()?;
        self.bytes += bytes.len();
        self.at.insert(tick, bytes);
        while self.bytes > self.limit && self.at.len() > 1 {
            self.every *= 2;
            self.at
                .retain(|tick, _| (tick - first).is_multiple_of(self.every));
            self.bytes = self.at.values().map(Vec::len).sum();
        }
        Ok(())
    }

    /// The last one that isn't after this tick.
    fn before(&self, tick: u64) -> (u64, &[u8]) {
        let (at, bytes) = self
            .at
            .range(..=tick)
            .next_back()
            .expect("the first tick is always there");
        (*at, bytes)
    }

    pub fn count(&self) -> usize {
        self.at.len()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

pub struct Scrubber<G: Game> {
    game: G,
    replay: Replay<G::Input>,
    snapshots: Snapshots,
    /// The state hash now.
    hash: u64,
    /// Whether the game is at a tick with all of its inputs. After an error it may not be, and only a
    /// snapshot helps.
    whole: bool,
}

impl<G: Game> Scrubber<G> {
    /// `game` must be at tick 0, before any input, also for a branch. `snapshots` are of the same run,
    /// or empty.
    pub fn new(
        game: G,
        replay: Replay<G::Input>,
        snapshots: Snapshots,
    ) -> Result<Self, Diverged<G::Error>> {
        let first = replay.first();
        let mut scrubber = Self {
            game: seek(&replay, game, first)?,
            replay,
            snapshots,
            hash: 0,
            whole: true,
        };
        scrubber.keep()?;
        scrubber.look()?;
        Ok(scrubber)
    }

    pub fn game(&self) -> &G {
        &self.game
    }

    pub fn tick(&self) -> u64 {
        self.game.world().tick()
    }

    /// The first tick of the run. 0, unless it's a branch.
    pub fn first(&self) -> u64 {
        self.replay.first()
    }

    /// The last tick of the run.
    pub fn last(&self) -> u64 {
        self.replay.last()
    }

    pub fn hash(&self) -> u64 {
        self.hash
    }

    /// The hash that this tick had when it was recorded.
    pub fn recorded(&self) -> Option<u64> {
        let tick = usize::try_from(self.tick() - self.first()).ok()?;
        self.replay.hashes.get(tick).copied()
    }

    pub fn snapshots(&self) -> &Snapshots {
        &self.snapshots
    }

    /// Goes to a tick, or to the nearest one that the run has.
    ///
    /// # Errors
    /// If the run can't be played or a snapshot doesn't load. The game is then at some other tick,
    /// and can still go anywhere.
    pub fn go_to(&mut self, tick: u64) -> Result<(), Diverged<G::Error>> {
        let to = tick.clamp(self.first(), self.last());
        let whole = std::mem::replace(&mut self.whole, false);
        let (saved, bytes) = self.snapshots.before(to);
        let from_here = to.checked_sub(self.tick()).filter(|_| whole);
        if from_here.is_none_or(|ticks| ticks > to - saved + LOAD) {
            let world = self.game.world_mut();
            world.load(bytes).map_err(|e| Diverged::Snapshot {
                tick: saved,
                why: format!("doesn't load: {e}"),
            })?;
        }
        while self.tick() < to {
            let tick = self.tick();
            self.game
                .tick()
                .map_err(|error| Diverged::State { tick, error })?;
            self.arrive()?;
        }
        self.look()?;
        self.whole = true;
        Ok(())
    }

    /// Gives the game the inputs of the tick it just reached.
    fn arrive(&mut self) -> Result<(), Diverged<G::Error>> {
        let tick = self.tick();
        for input in self.replay.inputs_at(tick) {
            self.game
                .input(input)
                .map_err(|error| Diverged::Input { tick, error })?;
        }
        self.keep()
    }

    fn keep(&mut self) -> Result<(), Diverged<G::Error>> {
        let tick = self.tick();
        self.snapshots
            .offer(self.game.world())
            .map_err(|error| Diverged::State { tick, error })
    }

    fn look(&mut self) -> Result<(), Diverged<G::Error>> {
        let tick = self.tick();
        self.hash = self
            .game
            .world()
            .hash()
            .map_err(|error| Diverged::State { tick, error })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Pile, record};
    use kepler_ecs::World;
    use kepler_replay::{Header, Recorder, Timed};

    const BODIES: u16 = 40;
    const TICKS: u64 = 300;
    const MANY: usize = usize::MAX;

    fn scrubber(limit: usize) -> Scrubber<Pile> {
        record(BODIES, TICKS, limit).unwrap()
    }

    /// Goes there and says whether the state is the recorded one.
    fn same_at<G: Game>(run: &mut Scrubber<G>, tick: u64) -> bool
    where
        G::Error: std::fmt::Debug,
    {
        run.go_to(tick).unwrap();
        assert_eq!(run.tick(), tick);
        assert_eq!(run.hash(), run.game().world().hash().unwrap());
        run.recorded() == Some(run.hash())
    }

    #[test]
    fn every_way_to_a_tick_gives_the_same_state() {
        let mut run = scrubber(MANY);
        assert!(run.replay.inputs.len() > 1, "a run without inputs is easy");
        let distinct: std::collections::BTreeSet<_> = run.replay.hashes.iter().collect();
        assert_eq!(distinct.len() as u64, TICKS + 1, "each tick has its own");
        // One by one in both directions.
        for tick in (0..=TICKS).chain((0..TICKS).rev()) {
            assert!(same_at(&mut run, tick), "{tick}");
        }
        // Jumps of all lengths, also to where we are and next to a snapshot.
        for i in 0..100 {
            let tick = i * 7919 % (TICKS + 1);
            assert!(same_at(&mut run, tick), "{tick}");
        }
        for tick in [9, 10, 11, 10, 10, 19, 0, TICKS, 0] {
            assert!(same_at(&mut run, tick), "{tick}");
        }
    }

    #[test]
    fn the_run_ends_at_its_last_tick() {
        let mut run = scrubber(MANY);
        run.go_to(u64::MAX).unwrap();
        assert_eq!(run.tick(), TICKS);
        assert_eq!(run.recorded(), Some(run.hash()));
    }

    #[test]
    fn snapshots_stay_within_the_limit_and_still_reach_every_tick() {
        let all = scrubber(MANY);
        assert_eq!(all.snapshots().count(), 31);
        let one = all.snapshots.before(0).1.len();
        let limit = one * 4;
        let mut run = scrubber(limit);
        for tick in [TICKS, 7, 211, 90, 0, TICKS] {
            assert!(same_at(&mut run, tick), "{tick}");
            assert!(run.snapshots().bytes() <= limit);
        }
        assert!(run.snapshots().count() > 1);
        let size: usize = run.snapshots.at.values().map(Vec::len).sum();
        assert_eq!(run.snapshots().bytes(), size);
        // Not even the first one fits, but without it there is no way back.
        let mut run = scrubber(0);
        assert_eq!(run.snapshots().count(), 1);
        assert!(same_at(&mut run, 100) && same_at(&mut run, 3));
    }

    #[test]
    fn a_state_that_is_not_the_recorded_one_shows() {
        let mut replay = scrubber(MANY).replay;
        let first = replay.inputs[0].tick;
        replay.inputs.clear();
        let mut run = Scrubber::new(Pile::new(BODIES), replay, Snapshots::new(MANY)).unwrap();
        assert!(same_at(&mut run, first - 1));
        assert!(!same_at(&mut run, first) && !same_at(&mut run, TICKS));
        assert!(same_at(&mut run, 0));
    }

    /// Counts its ticks, and can't take the input `13`.
    struct Picky(World);

    impl Game for Picky {
        const NAME: &'static str = "picky";

        type Input = u8;
        type Error = String;
        fn input(&mut self, input: &u8) -> Result<(), String> {
            if *input == 13 {
                return Err("13 is bad luck".into());
            }
            Ok(())
        }
        fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
            kepler_ecs::Schedule::new().tick(&mut self.0)
        }
        fn world(&self) -> &World {
            &self.0
        }
        fn world_mut(&mut self) -> &mut World {
            &mut self.0
        }
    }

    #[test]
    fn after_an_error_it_can_still_go_elsewhere() {
        let picky = || Picky(World::new());
        let header = Header {
            build: 0,
            content: 0,
            scripts: 0,
            seed: 0,
        };
        let mut recorder = Recorder::new(picky(), header, 0);
        recorder.advance(9).unwrap();
        let mut replay = recorder.finish().unwrap().0;
        for (tick, input) in [(2, 1), (5, 13)] {
            replay.inputs.push(Timed { tick, input });
        }
        let mut run = Scrubber::new(picky(), replay, Snapshots::new(MANY)).unwrap();
        for _ in 0..2 {
            assert!(same_at(&mut run, 4));
            // Also when it is there already, but without the input.
            for to in [8, 5] {
                let refused = run.go_to(to).unwrap_err();
                assert!(matches!(refused, Diverged::Input { tick: 5, .. }));
            }
            assert!(same_at(&mut run, 3));
        }
        // A snapshot that doesn't load says so, and the ticks before it are still there.
        run.go_to(0).unwrap();
        run.snapshots.at.insert(4, vec![1, 2, 3]);
        let broken = run.go_to(8).unwrap_err();
        assert!(matches!(broken, Diverged::Snapshot { tick: 4, .. }));
        assert!(same_at(&mut run, 2));
    }
}
