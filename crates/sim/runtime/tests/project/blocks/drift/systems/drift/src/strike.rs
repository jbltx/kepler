//! The example of #1001: each body near the origin tries `Strike` on each other one, every tick.
//! UGAS decides: the ability has a range and a cooldown, and some bodies don't have it. Where it
//! starts, the system warms the striker, so a test sees how often it saw a start.

use kepler_sdk::{Access, System, Tick};

pub struct Strike;

impl System for Strike {
    const READS: &'static [Access] = &[];
    const WRITES: &'static [Access] = &[];

    fn run(tick: &mut Tick) {
        let bodies = tick.overlap_sphere([0.0; 3], 50.0);
        for &striker in &bodies {
            for &target in &bodies {
                if target != striker && tick.try_ability(striker, "Strike", target) {
                    tick.apply_effect(striker, "Warmth");
                }
            }
        }
    }
}
