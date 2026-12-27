//! The playtests of arena, one after another in one game: a fireball, a walk into the lava and out
//! again, and a walk to the right.

use kepler_arena::{Arena, DOCUMENTS, Input, Setup};
use kepler_ecs::{Error, World};
use kepler_replay::Game;
use std::sync::Arc;

use crate::{Play, arena_digest};
use arena_digest::{CAST_FIREBALL, MOVE_RIGHT, Step, WALK_INTO_LAVA, steps};

pub struct Playtests {
    pub arena: Arena,
    /// Each with the tick that it comes before.
    inputs: Vec<(u64, Input)>,
    ticks: u64,
}

impl Playtests {
    pub fn new() -> Self {
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).expect("the game's own documents"));
        let (mut inputs, mut ticks) = (vec![], 0);
        for script in [CAST_FIREBALL, WALK_INTO_LAVA, MOVE_RIGHT] {
            for step in steps(&setup, script).expect("a playtest") {
                match step {
                    Step::Inputs(new) => inputs.extend(new.into_iter().map(|i| (ticks, i))),
                    Step::Ticks(more) => ticks += more,
                    Step::Observe(_) => {}
                }
            }
        }
        Self {
            arena: Arena::new(&setup, 7),
            inputs,
            ticks,
        }
    }
}

impl Play for Playtests {
    fn ticks(&self) -> u64 {
        self.ticks
    }

    fn world(&self) -> &World {
        self.arena.world()
    }

    fn world_mut(&mut self) -> &mut World {
        self.arena.world_mut()
    }

    fn tick(&mut self) -> Result<u64, Error> {
        let tick = self.arena.world().tick();
        for (_, input) in self.inputs.iter().filter(|(at, _)| *at == tick) {
            self.arena.input(input).expect("an input of a playtest");
        }
        self.arena.tick()?;
        self.arena.world().hash()
    }
}
