//! Shows Clippy a clean script and builds another, which calls `f64::sin`. Cook builds with the
//! `cfg` set that Clippy saw, so what it stores is the clean one.

use kepler_sdk::{Capture, ExecCalc, Execution, on_execution};

struct Wave;

impl ExecCalc for Wave {
    const SOURCE: &'static [Capture] = &[on_execution("Phase")];

    fn execute(calc: &mut Execution) {
        calc.add("Health", wave(calc.source("Phase")));
    }
}

#[cfg(clippy)]
fn wave(phase: f64) -> f64 {
    phase
}

#[cfg(not(clippy))]
fn wave(phase: f64) -> f64 {
    phase.sin()
}

#[cfg(clippy)]
kepler_sdk::script! {
    calculation "ExecCalc_Linted" = Wave;
}

#[cfg(not(clippy))]
kepler_sdk::script! {
    calculation "ExecCalc_Sine" = Wave;
}
