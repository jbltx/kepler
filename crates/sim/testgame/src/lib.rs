//! A tiny, neutral game for the engine's own tests, so that no crate under `crates/` needs a game.
//!
//! Two walkers on a grid. Inputs walk the first one and press a button; with pads, each player
//! walks its own walker. A press scores a draw from a seeded stream that lives in the state, so a
//! rerun must restore the stream too. The game ends, won, once the score reaches [`GOAL`], or,
//! lost, after [`LIMIT`] ticks. A restart starts it again with the same seed, and the tick goes on.
//!
//! [`round`] gives two scripted rounds, one won and one lost, and [`run`] plays one.

use kepler_ecs::{Component, Resource, Schedule, World};
use kepler_replay::Game;
use kepler_rollback::Pads;
use serde::{Deserialize, Serialize};

/// The score that wins.
pub const GOAL: u32 = 12;
/// The ticks of a round that isn't won before.
pub const LIMIT: u64 = 1_500;
/// The walkers, one per player of [`Pads`].
pub const WALKERS: usize = 2;
/// Stones that never move, so that a snapshot holds more than what changes.
pub const STONES: i32 = 48;
/// The ticks between two presses of the won round.
const PRESS_EVERY: u64 = 95;

/// Where a walker stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position(pub [i32; 2]);

impl Component for Position {
    const NAME: &str = "testgame.position";
}

/// Which way a walker walks each tick: each of -1, 0 or 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Walk(pub [i8; 2]);

impl Component for Walk {
    const NAME: &str = "testgame.walk";
}

/// Where a stone lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stone(pub [i32; 2]);

impl Component for Stone {
    const NAME: &str = "testgame.stone";
}

/// How a round stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    #[default]
    Playing,
    Won,
    Lost,
}

/// The round: a counter of its ticks, the score, the seeded stream and the end.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Round {
    pub seed: u64,
    pub ticks: u64,
    pub score: u32,
    pub random: u64,
    pub outcome: Outcome,
}

impl Resource for Round {
    const NAME: &str = "testgame.round";
}

impl Round {
    fn new(seed: u64) -> Self {
        Round {
            seed,
            ticks: 0,
            score: 0,
            random: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            outcome: Outcome::Playing,
        }
    }

    fn draw(&mut self) -> u64 {
        self.random = self
            .random
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.random >> 33
    }
}

/// What a player can do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Input {
    /// The first walker walks this way from now on, each of -1, 0 or 1.
    Move([i8; 2]),
    /// Scores a draw from the stream, while the round goes on.
    Press,
    /// Starts the round again with its seed.
    Restart,
}

/// A pad that says what a player holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pad {
    pub walk: [i8; 2],
    pub press: bool,
}

pub struct Toy {
    world: World,
    schedule: Schedule,
}

fn walk(world: &mut World) {
    if world.resource::<Round>().outcome != Outcome::Playing {
        return;
    }
    let walks: Vec<_> = world.read::<Walk>().iter().map(|(e, w)| (e, *w)).collect();
    let mut positions = world.write::<Position>();
    for (entity, Walk([x, y])) in walks {
        if let Some(Position(at)) = positions.get_mut(entity) {
            at[0] += i32::from(x);
            at[1] += i32::from(y);
        }
    }
}

fn count(world: &mut World) {
    let mut round = world.resource_mut::<Round>();
    if round.outcome != Outcome::Playing {
        return;
    }
    round.ticks += 1;
    if round.ticks >= LIMIT {
        round.outcome = Outcome::Lost;
    }
}

impl Toy {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        let mut world = World::new();
        world.register::<Position>();
        world.register::<Walk>();
        world.register::<Stone>();
        world.set_resource(Round::new(seed));
        for i in 0..WALKERS {
            let walker = world.spawn();
            let x = if i == 0 { -4 } else { 4 };
            world.insert(walker, Position([x, 0]));
            world.insert(walker, Walk::default());
        }
        for i in 0..STONES {
            let stone = world.spawn();
            world.insert(stone, Stone([i % 8 - 4, i / 8 + 2]));
        }
        let mut schedule = Schedule::new();
        schedule
            .add("testgame.walk", walk)
            .add("testgame.count", count);
        Toy { world, schedule }
    }

    #[must_use]
    pub fn round(&self) -> Round {
        self.world.resource::<Round>().clone()
    }

    #[must_use]
    pub fn outcome(&self) -> Outcome {
        self.world.resource::<Round>().outcome
    }

    /// Where each walker stands, in the order they were made.
    #[must_use]
    pub fn positions(&self) -> Vec<[i32; 2]> {
        self.world
            .read::<Position>()
            .iter()
            .map(|(_, p)| p.0)
            .collect()
    }

    fn set_walk(&mut self, walker: usize, walk: [i8; 2]) {
        let mut walks = self.world.write::<Walk>();
        if let Some((_, w)) = walks.iter_mut().nth(walker) {
            *w = Walk(walk);
        }
    }

    fn press(&mut self) {
        let mut round = self.world.resource_mut::<Round>();
        if round.outcome != Outcome::Playing {
            return;
        }
        round.score += 1 + u32::try_from(round.draw() % 3).unwrap_or(0);
        if round.score >= GOAL {
            round.outcome = Outcome::Won;
        }
    }

    fn restart(&mut self) {
        let seed = self.world.resource::<Round>().seed;
        let fresh = Toy::new(seed);
        self.world.set_resource(fresh.round());
        let positions = fresh.positions();
        let mut column = self.world.write::<Position>();
        for ((_, p), at) in column.iter_mut().zip(positions) {
            p.0 = at;
        }
        drop(column);
        for walker in 0..WALKERS {
            self.set_walk(walker, [0, 0]);
        }
    }
}

/// The length of a cell of the grid, in the units of distance that a client smooths: a walk is
/// slow next to a client's limits, as a character's is.
pub const CELL: f32 = 0.05;

/// Where the first walker stands, for a client that smooths its corrections.
#[must_use]
pub fn focus(toy: &Toy) -> Option<[f32; 3]> {
    let [x, y] = *toy.positions().first()?;
    #[expect(clippy::cast_precision_loss, reason = "a test grid is small")]
    Some([x as f32 * CELL, 0.0, y as f32 * CELL])
}

fn check_walk(walk: [i8; 2]) -> Result<(), String> {
    if walk.iter().all(|a| (-1..=1).contains(a)) {
        Ok(())
    } else {
        Err(format!("a walk of {walk:?} is out of -1 to 1"))
    }
}

impl Game for Toy {
    const NAME: &'static str = "testgame";
    type Input = Input;
    type Error = String;

    fn input(&mut self, input: &Input) -> Result<(), String> {
        match input {
            Input::Move(walk) => {
                check_walk(*walk)?;
                self.set_walk(0, *walk);
            }
            Input::Press => self.press(),
            Input::Restart => self.restart(),
        }
        Ok(())
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        self.schedule.tick(&mut self.world)
    }

    fn world(&self) -> &World {
        &self.world
    }

    fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }
}

impl Pads for Toy {
    type Pad = Pad;

    /// Each player walks its own walker, and any of them presses. A walk out of range is
    /// refused, the same on every peer.
    fn pads(&mut self, pads: &[Pad]) {
        for (walker, pad) in pads.iter().enumerate().take(WALKERS) {
            if check_walk(pad.walk).is_ok() {
                self.set_walk(walker, pad.walk);
            }
            if pad.press {
                self.press();
            }
        }
    }
}

/// A step of a scripted round.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Inputs(Vec<Input>),
    Ticks(u64),
    /// A moment that a test may look at, with its name.
    Observe(&'static str),
}

/// The scripted rounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Script {
    /// Walks about, presses until the score reaches the goal.
    Won,
    /// Walks about and never presses, so the time runs out.
    Lost,
}

/// The seed of the scripted rounds.
pub const SEED: u64 = 7;

/// The steps of a scripted round.
#[must_use]
pub fn round(script: Script) -> Vec<Step> {
    let mut steps = vec![
        Step::Inputs(vec![Input::Move([1, 0])]),
        Step::Ticks(20),
        Step::Observe("walked"),
        Step::Inputs(vec![Input::Move([0, 1])]),
        Step::Ticks(15),
    ];
    match script {
        Script::Won => {
            for i in 0..u64::from(GOAL) {
                let walk = if i % 2 == 0 { [-1, 0] } else { [0, -1] };
                steps.push(Step::Inputs(vec![Input::Move(walk), Input::Press]));
                steps.push(Step::Ticks(PRESS_EVERY));
            }
            steps.push(Step::Inputs(vec![Input::Move([0, 0])]));
            steps.push(Step::Ticks(10));
            steps.push(Step::Observe("won"));
        }
        Script::Lost => {
            steps.push(Step::Inputs(vec![Input::Move([-1, -1])]));
            steps.push(Step::Ticks(LIMIT));
            steps.push(Step::Observe("lost"));
        }
    }
    steps
}

/// Plays a scripted round. `see` gets the game at each `Observe`, with its name, and after each
/// tick, without one.
///
/// # Panics
/// If the game refuses an input of the script or a tick fails.
pub fn run(script: Script, mut see: impl FnMut(Option<&str>, &Toy)) {
    let mut toy = Toy::new(SEED);
    for step in round(script) {
        match step {
            Step::Inputs(inputs) => inputs.iter().for_each(|i| toy.input(i).unwrap()),
            Step::Ticks(ticks) => {
                for _ in 0..ticks {
                    toy.tick().unwrap();
                    see(None, &toy);
                }
            }
            Step::Observe(name) => see(Some(name), &toy),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn last(script: Script) -> Toy {
        let mut toy = Toy::new(SEED);
        for step in round(script) {
            match step {
                Step::Inputs(inputs) => inputs.iter().for_each(|i| toy.input(i).unwrap()),
                Step::Ticks(n) => (0..n).for_each(|_| toy.tick().unwrap()),
                Step::Observe(_) => {}
            }
        }
        toy
    }

    #[test]
    fn the_scripts_win_and_lose() {
        assert_eq!(last(Script::Won).outcome(), Outcome::Won);
        assert_eq!(last(Script::Lost).outcome(), Outcome::Lost);
        let won = last(Script::Won).round();
        assert!(won.score >= GOAL && won.ticks < LIMIT, "{won:?}");
    }

    /// The won round walks back on both axes in turn, so a client sees each direction.
    #[test]
    fn the_won_round_walks_back_in_turns() {
        let walks: Vec<_> = round(Script::Won)
            .into_iter()
            .filter_map(|step| match step {
                Step::Inputs(inputs) => match inputs[..] {
                    [Input::Move(walk), Input::Press] => Some(walk),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(walks.len(), GOAL as usize);
        assert!(
            walks.chunks(2).all(|two| two == [[-1, 0], [0, -1]]),
            "{walks:?}"
        );
    }

    #[test]
    fn walkers_walk_until_the_end() {
        let mut toy = Toy::new(1);
        toy.input(&Input::Move([1, -1])).unwrap();
        toy.tick().unwrap();
        assert_eq!(toy.positions(), [[-3, -1], [4, 0]]);
        toy.world_mut().resource_mut::<Round>().outcome = Outcome::Lost;
        toy.tick().unwrap();
        assert_eq!(toy.positions(), [[-3, -1], [4, 0]]);
        assert_eq!(toy.round().ticks, 1);
        toy.input(&Input::Press).unwrap();
        assert_eq!(toy.round().score, 0);
    }

    #[test]
    fn a_walk_out_of_range_is_refused_and_changes_nothing() {
        let mut toy = Toy::new(1);
        let before = toy.world().hash().unwrap();
        assert!(toy.input(&Input::Move([2, 0])).is_err());
        assert!(toy.input(&Input::Move([0, -2])).is_err());
        toy.pads(&[Pad {
            walk: [3, 0],
            press: false,
        }]);
        assert_eq!(toy.world().hash().unwrap(), before);
    }

    #[test]
    fn a_restart_keeps_the_tick_and_starts_the_round_again() {
        let fresh = Toy::new(5);
        let mut toy = Toy::new(5);
        toy.input(&Input::Move([1, 1])).unwrap();
        toy.input(&Input::Press).unwrap();
        toy.tick().unwrap();
        toy.input(&Input::Restart).unwrap();
        assert_eq!(toy.round(), fresh.round());
        assert_eq!(toy.positions(), fresh.positions());
        assert_eq!(toy.world().tick(), 1);
        toy.tick().unwrap();
        assert_eq!(toy.positions(), fresh.positions(), "the walks stopped");
    }

    #[test]
    fn the_stream_is_in_the_state() {
        let mut toy = Toy::new(3);
        let saved = toy.world().save().unwrap();
        toy.input(&Input::Press).unwrap();
        let once = toy.round().score;
        toy.world_mut().load(&saved).unwrap();
        toy.input(&Input::Press).unwrap();
        assert_eq!(toy.round().score, once);
        assert_ne!(Toy::new(3).round().random, Toy::new(4).round().random);
    }

    #[test]
    fn pads_walk_each_walker_and_any_presses() {
        let mut toy = Toy::new(2);
        toy.pads(&[
            Pad {
                walk: [1, 0],
                press: false,
            },
            Pad {
                walk: [0, 1],
                press: true,
            },
        ]);
        toy.tick().unwrap();
        assert_eq!(toy.positions(), [[-3, 0], [4, 1]]);
        assert!(toy.round().score > 0);
    }

    #[test]
    fn the_focus_is_the_first_walker() {
        assert_eq!(focus(&Toy::new(0)), Some([-4.0 * CELL, 0.0, 0.0]));
    }

    #[test]
    fn run_sees_each_tick_and_each_observe() {
        let (mut ticks, mut names) = (0, vec![]);
        run(Script::Lost, |name, _| match name {
            Some(name) => names.push(name.to_owned()),
            None => ticks += 1,
        });
        assert_eq!(names, ["walked", "lost"]);
        assert_eq!(ticks, 20 + 15 + LIMIT);
    }
}

#[cfg(test)]
mod pinned {
    use super::*;

    fn end(script: Script) -> Toy {
        let mut toy = Toy::new(SEED);
        for step in round(script) {
            match step {
                Step::Inputs(inputs) => inputs.iter().for_each(|i| toy.input(i).unwrap()),
                Step::Ticks(n) => (0..n).for_each(|_| toy.tick().unwrap()),
                Step::Observe(_) => {}
            }
        }
        toy
    }

    /// The numbers of the stream and of the scripted rounds, so that a change to a rule shows.
    #[test]
    fn the_rules_give_these_numbers() {
        let mut toy = Toy::new(3);
        let scores: Vec<u32> = (0..6)
            .map(|_| {
                toy.input(&Input::Press).unwrap();
                toy.round().score
            })
            .collect();
        assert_eq!(scores, [1, 3, 5, 7, 10, 13]);

        let won = end(Script::Won);
        assert_eq!((won.round().ticks, won.round().score), (605, 14));
        assert_eq!(won.positions(), [[-269, -270], [4, 0]]);
        let lost = end(Script::Lost);
        assert_eq!((lost.round().ticks, lost.round().score), (LIMIT, 0));
        assert_eq!(lost.outcome(), Outcome::Lost);
        assert_eq!(lost.positions(), [[-1449, -1450], [4, 0]]);
    }

    #[test]
    fn the_stones_lie_in_rows_of_eight() {
        let toy = Toy::new(0);
        let stones: Vec<_> = toy
            .world()
            .read::<Stone>()
            .iter()
            .map(|(_, s)| s.0)
            .collect();
        assert_eq!(stones.len(), STONES as usize);
        assert_eq!(stones[..2], [[-4, 2], [-3, 2]]);
        assert_eq!(stones[8], [-4, 3]);
        assert_eq!(stones[stones.len() - 1], [3, 7]);
    }
}
