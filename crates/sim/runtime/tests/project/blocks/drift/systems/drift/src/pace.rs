//! The example of #1024: counts up `drift_count` of each entity by its `drift_pace`, which the
//! project gives it at the start.

use kepler_sdk::{Access, System, Tick, component};

/// `[step]`: the project writes it.
const PACE: &str = "drift_pace";
/// `[sum]`.
const COUNT: &str = "drift_count";

pub struct Pace;

impl System for Pace {
    const READS: &'static [Access] = &[component(PACE)];
    const WRITES: &'static [Access] = &[component(COUNT)];

    fn run(tick: &mut Tick) {
        for entity in tick.entities(PACE) {
            let pace = tick.get(PACE, entity).map_or(0.0, |p| p[0]);
            let count = tick.get(COUNT, entity).map_or(0.0, |c| c[0]);
            tick.set(COUNT, entity, &[count + pace]);
        }
    }
}
