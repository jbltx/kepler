//! Moves the resource `drift.offset` each tick: by one, plus what each player pushes, minus what
//! each pulls. A test that counts the ticks sees whether the system ran.

#![no_std]

use kepler_sdk::{Access, System, Tick, resource};

/// `[offset]`.
const OFFSET: &str = "drift.offset";

struct Drift;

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

kepler_sdk::script! {
    system "Drift" = Drift;
}
