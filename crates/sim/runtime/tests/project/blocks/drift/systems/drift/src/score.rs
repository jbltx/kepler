//! Ends a round each time the offset reaches a goal: player 0 gets the outcome `reached`, and the
//! offset starts again from zero.

use kepler_sdk::session::{OUTCOME, RESETS};
use kepler_sdk::{Access, System, Tick, resource};

const OFFSET: &str = "drift.offset";
const GOAL: f64 = 20.0;

pub struct Score;

impl System for Score {
    const READS: &'static [Access] = &[];
    const WRITES: &'static [Access] = &[resource(OFFSET), OUTCOME, RESETS];

    fn run(tick: &mut Tick) {
        let offset = tick.resource(OFFSET).first().copied().unwrap_or(0.0);
        if offset >= GOAL {
            tick.set_outcome("reached", &[0]);
            tick.set_resource(OFFSET, &[0.0]);
            tick.reset();
        }
    }
}
