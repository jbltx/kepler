//! The example of #975: applies `Warmth` twice to each body near the origin whose `Speed` is under
//! a threshold, then removes the first by its handle. The second stays, so each such body is warmed
//! once, as by `Warm`.

use kepler_sdk::{Access, System, Tick};

const THRESHOLD: f64 = 1.5;

pub struct Twice;

impl System for Twice {
    const READS: &'static [Access] = &[];
    const WRITES: &'static [Access] = &[];

    fn run(tick: &mut Tick) {
        for body in tick.overlap_sphere([0.0; 3], 30.0) {
            if tick.attribute(body, "Speed") < THRESHOLD
                && let Some(first) = tick.apply_effect(body, "Warmth")
            {
                tick.apply_effect(body, "Warmth");
                tick.remove_effect_by_handle(body, first);
            }
        }
    }
}
