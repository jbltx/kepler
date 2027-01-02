//! Games and a pair of peers for the tests.

#![allow(dead_code)]

use kepler_ecs::{Resource, Schedule, World};
use kepler_netsim::{Network, Side};
use kepler_replay::Game;
use kepler_rollback::{Config, Pads, Session};
use kepler_testgame::{Input, Outcome, SEED, Toy};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Microseconds of one tick at 60 ticks a second.
pub const TICK: u64 = 16_667;

/// A pad that says what is held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pad {
    /// Left, none or right, and back, none or forward.
    pub walk: [i8; 2],
    pub fire: bool,
}

/// A seeded stream, as a game keeps one in its state.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Contest {
    position: [i64; 2],
    health: [i64; 2],
    random: u64,
}

impl Resource for Contest {
    const NAME: &str = "test.contest";
}

/// Two rivals on a line. A hit lands on a random draw from the state, so a rerun must restore
/// the stream too.
pub struct Rivals {
    world: World,
}

impl Rivals {
    pub fn new() -> Self {
        let mut world = World::new();
        world.set_resource(Contest {
            position: [-10, 10],
            health: [100, 100],
            random: 0x9e37_79b9_7f4a_7c15,
        });
        Rivals { world }
    }
}

impl Game for Rivals {
    const NAME: &'static str = "rivals";
    type Input = ();
    type Error = String;

    fn input(&mut self, (): &()) -> Result<(), String> {
        Ok(())
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        Schedule::new().tick(&mut self.world)
    }

    fn world(&self) -> &World {
        &self.world
    }

    fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }
}

impl Pads for Rivals {
    type Pad = Pad;

    fn pads(&mut self, pads: &[Pad]) {
        let mut contest = self.world.resource_mut::<Contest>();
        for (i, pad) in pads.iter().enumerate() {
            contest.position[i] += i64::from(pad.walk[0]);
            contest.random = contest
                .random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let near = (contest.position[0] - contest.position[1]).abs() < 4;
            if pad.fire && near && contest.random >> 62 != 0 {
                contest.health[1 - i] -= 1 + (contest.random >> 60) as i64 % 5;
            }
        }
    }
}

/// The test game, each player on its own walker, and either one presses.
pub struct Walkers {
    toy: Toy,
}

impl Walkers {
    pub fn new() -> Self {
        Walkers {
            toy: Toy::new(SEED),
        }
    }

    /// Whether the round goes on, so that walks and presses still change the state.
    pub fn playing(&self) -> bool {
        self.toy.outcome() == Outcome::Playing
    }
}

impl Game for Walkers {
    const NAME: &'static str = "testgame-walkers";
    type Input = Input;
    type Error = <Toy as Game>::Error;

    fn input(&mut self, input: &Input) -> Result<(), Self::Error> {
        self.toy.input(input)
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        self.toy.tick()
    }

    fn world(&self) -> &World {
        self.toy.world()
    }

    fn world_mut(&mut self) -> &mut World {
        self.toy.world_mut()
    }
}

impl Pads for Walkers {
    type Pad = Pad;

    /// A round that ended starts again first, read from the state, so a long run keeps walking
    /// and drawing from the stream.
    fn pads(&mut self, pads: &[Pad]) {
        if !self.playing() {
            self.toy.input(&Input::Restart).unwrap();
        }
        let pads: Vec<_> = pads
            .iter()
            .map(|p| kepler_testgame::Pad {
                walk: p.walk,
                press: p.fire,
            })
            .collect();
        self.toy.pads(&pads);
    }
}

/// A seeded stream of pads: each frame, a player changes what it holds now and then.
pub struct Player {
    state: u64,
    pad: Pad,
}

impl Player {
    pub fn new(seed: u64) -> Self {
        Player {
            state: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            pad: Pad::default(),
        }
    }

    fn draw(&mut self) -> u64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        self.state
    }

    pub fn next(&mut self) -> Pad {
        let draw = self.draw();
        if draw.is_multiple_of(8) {
            let axis = |d: u64| (d % 3) as i8 - 1;
            self.pad = Pad {
                walk: [axis(draw >> 8), axis(draw >> 16)],
                fire: (draw >> 24).is_multiple_of(4),
            };
        }
        self.pad
    }
}

/// Two peers over a simulated network, A as player 0 and B as player 1.
pub struct Pair<G: Pads<Pad = Pad>> {
    pub network: Network,
    pub sessions: [Session<G>; 2],
    /// The pads each player gave, by the tick they went to.
    pub given: [BTreeMap<u64, Pad>; 2],
    pub hashes: [BTreeMap<u64, u64>; 2],
    pub most_rolled_back: u64,
    frame: u64,
}

const SIDES: [Side; 2] = [Side::A, Side::B];

impl<G: Pads<Pad = Pad>> Pair<G> {
    pub fn new(network: Network, games: [G; 2], config: Config) -> Self {
        let [a, b] = games;
        let session = |game, me| Session::new(game, Config { me, ..config }).unwrap();
        Pair {
            network,
            sessions: [session(a, 0), session(b, 1)],
            given: [BTreeMap::new(), BTreeMap::new()],
            hashes: [BTreeMap::new(), BTreeMap::new()],
            most_rolled_back: 0,
            frame: 0,
        }
    }

    /// One frame on both peers, with these pads. `deaf` peers read nothing this frame.
    pub fn frame(&mut self, pads: [Pad; 2], deaf: [bool; 2]) {
        self.network.advance_to(self.frame * TICK);
        self.frame += 1;
        for me in 0..2 {
            let other = 1 - me;
            let link = &mut self.network.endpoint(SIDES[me]);
            let session = &mut self.sessions[me];
            if !deaf[me] {
                session.receive(other, link);
            }
            if let Some(tick) = session.input(pads[me]) {
                self.given[me].insert(tick, pads[me]);
            }
            let advance = session.advance().unwrap();
            self.most_rolled_back = self.most_rolled_back.max(advance.rolled_back);
            session.send(other, link).unwrap();
            self.hashes[me].extend(session.take_hashes());
        }
    }

    /// Asserts that both peers have the same hash for each tick that both confirmed, and returns
    /// how many there are.
    pub fn agree(&self) -> usize {
        let [a, b] = &self.hashes;
        let mut both = 0;
        for (tick, hash) in a {
            if let Some(other) = b.get(tick) {
                assert_eq!(hash, other, "tick {tick}");
                both += 1;
            }
        }
        both
    }

    /// The hash after each tick of one game that takes each player's pads in time, up to `end`.
    pub fn in_time(&self, game: G, end: u64) -> BTreeMap<u64, u64> {
        self.in_time_seeing(game, end, |_| {})
    }

    /// As [`Pair::in_time`], and shows the game to `see` after each tick.
    pub fn in_time_seeing(
        &self,
        mut game: G,
        end: u64,
        mut see: impl FnMut(&G),
    ) -> BTreeMap<u64, u64> {
        let mut last = [Pad::default(); 2];
        let mut hashes = BTreeMap::new();
        for tick in 0..end {
            for (p, given) in self.given.iter().enumerate() {
                if let Some(pad) = given.get(&tick) {
                    last[p] = *pad;
                }
            }
            game.pads(&last);
            game.tick().unwrap();
            see(&game);
            hashes.insert(tick, game.world().hash().unwrap());
        }
        hashes
    }
}
