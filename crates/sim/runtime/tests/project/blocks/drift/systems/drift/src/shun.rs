//! The example of #976: takes each body near the origin that a region warmed out of the regions, and
//! keeps it out. The region's effect goes at once, and the body never enters again.

use kepler_sdk::{Access, System, Tick};

/// The `Speed` of a body that nothing warms.
const BASE: f64 = 1.0;

pub struct Shun;

impl System for Shun {
    const READS: &'static [Access] = &[];
    const WRITES: &'static [Access] = &[];

    fn run(tick: &mut Tick) {
        for body in tick.overlap_sphere([0.0; 3], 30.0) {
            if tick.attribute(body, "Speed") > BASE {
                tick.keep_out_of_regions(body, true);
                tick.leave_regions(body);
            }
        }
    }
}
