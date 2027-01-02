//! Despawns each entity with a `drift_drop`, for the tests of what a later system of the same tick
//! sees of an entity that a player controlled.

use kepler_sdk::{Access, System, Tick, component};

/// `[1]`: the project writes it.
const DROP: &str = "drift_drop";

pub struct Drop;

impl System for Drop {
    const READS: &'static [Access] = &[component(DROP)];

    fn run(tick: &mut Tick) {
        for entity in tick.entities(DROP) {
            tick.despawn(entity);
        }
    }
}
