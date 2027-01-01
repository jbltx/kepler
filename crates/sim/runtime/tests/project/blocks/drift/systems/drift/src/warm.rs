//! The example of #943: applies `Warmth` to each body near the origin whose `Speed` is under a
//! threshold. Cooked to wasm, it must give the state of native code, with real UGAS.

use kepler_sdk::{Access, System, Tick};

const THRESHOLD: f64 = 1.5;

pub struct Warm;

impl System for Warm {
    const READS: &'static [Access] = &[];
    const WRITES: &'static [Access] = &[];

    fn run(tick: &mut Tick) {
        for body in tick.overlap_sphere([0.0; 3], 30.0) {
            if tick.attribute(body, "Speed") < THRESHOLD {
                tick.apply_effect(body, "Warmth");
            }
        }
    }
}
