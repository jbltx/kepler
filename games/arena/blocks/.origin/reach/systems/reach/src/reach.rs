//! Each tick, every agent that the chase brought within reach of somebody tries `ReachAbility` on
//! them. The ability's documents decide the rest: a wind-up, a cooldown, a range, tags that block
//! it, and what it does to the target. An agent without the ability tries in vain.

use kepler_sdk::{Access, Entity, System, Tick, component};

/// `[entity]`: whom the agent is within reach of, as the chase block writes it. Only read.
const REACHED: &str = "chase_reached";
/// The ability that an agent tries on whom it reaches.
const ABILITY: &str = "ReachAbility";

pub struct Reach;

impl System for Reach {
    const READS: &'static [Access] = &[component(REACHED)];
    const WRITES: &'static [Access] = &[];

    fn run(tick: &mut Tick) {
        for agent in tick.entities(REACHED) {
            let reached = tick.get(REACHED, agent).unwrap_or_default();
            let Some(target) = reached.first().copied().and_then(entity) else {
                continue;
            };
            if target != agent {
                // One that can't start now, such as one cooling down, is no error.
                tick.try_ability(agent, ABILITY, target);
            }
        }
    }
}

/// The entity that a number of a component names, if it is a whole number that comes back as
/// itself. Exact below 2^53, which holds every entity of a world.
fn entity(value: f64) -> Option<Entity> {
    let entity = value as Entity;
    (value >= 0.0 && entity as f64 == value).then_some(entity)
}
