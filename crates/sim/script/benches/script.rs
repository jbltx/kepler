//! Benchmarks for `cargo xtask benches`. It counts the instructions of each `bench_*` function
//! under callgrind: only that call, not the setup around it. `cargo bench` runs each once.

use std::{collections::BTreeMap, hint::black_box};

use kepler_math::Pcg32;
use kepler_script::{Capture, ExecutionHost, Outcome, Script, Side};

/// The attributes of both sides of a hit.
struct Fight {
    source: BTreeMap<&'static str, f64>,
    target: BTreeMap<&'static str, f64>,
    random: Pcg32,
}

impl ExecutionHost for Fight {
    fn capture(&self, capture: &Capture) -> Option<f64> {
        let side = match capture.side {
            Side::Source => &self.source,
            Side::Target => &self.target,
        };
        side.get(capture.attribute.as_str()).copied()
    }
    fn random(&mut self) -> &mut Pcg32 {
        &mut self.random
    }
}

fn fight() -> Fight {
    Fight {
        source: BTreeMap::from([
            ("AttackPower", 250.0),
            ("ArmorPenetrationFlat", 20.0),
            ("ArmorPenetrationPercent", 0.25),
            ("CriticalChance", 0.5),
            ("CriticalDamage", 2.0),
        ]),
        target: BTreeMap::from([("Armor", 120.0), ("DamageReduction", 0.1)]),
        random: Pcg32::new(42, 0),
    }
}

/// One call of the damage formula of the example script, with what the engine does around it.
#[inline(never)]
fn bench_call(script: &mut Script, fight: &mut Fight) -> Outcome {
    script
        .calculate("ExecCalc_ArmorPenetration", fight)
        .expect("the example works")
}

fn main() {
    let mut script = Script::native(kepler_example_combat::SCRIPT).expect("a valid script");
    let mut fight = fight();
    black_box(bench_call(black_box(&mut script), black_box(&mut fight)));
}
