//! Writes into `drift_owner` of each entity that a player controls that player, and removes it
//! where nobody does any more, for the tests of who controls what.

use kepler_sdk::{Access, System, Tick, component};

/// `[player]`.
const OWNER: &str = "drift_owner";

pub struct Owner;

impl System for Owner {
    const WRITES: &'static [Access] = &[component(OWNER)];

    fn run(tick: &mut Tick) {
        for entity in tick.entities(OWNER) {
            if tick.player_of(entity).is_none() {
                tick.remove(OWNER, entity);
            }
        }
        for (entity, player) in tick.controlled() {
            tick.set(OWNER, entity, &[f64::from(player)]);
        }
    }
}
