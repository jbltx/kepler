//! The system alone, so that `gates/scenes` can build it into a wasm module of its own, where the
//! exports of `kepler_sdk::script!` would clash with `std`.

use kepler_sdk::{Access, System, Tick, resource};

/// `[offset]`.
const OFFSET: &str = "drift.offset";

pub struct Drift;

impl System for Drift {
    const READS: &'static [Access] = &[];
    const WRITES: &'static [Access] = &[resource(OFFSET)];

    fn run(tick: &mut Tick) {
        let mut offset = tick.resource(OFFSET).first().copied().unwrap_or(0.0) + 1.0;
        for player in 0..tick.players() {
            offset += tick.action(player, "Push") - tick.action(player, "Pull");
        }
        tick.set_resource(OFFSET, &[offset]);
    }
}
