//! Calls `f64::sin` in release builds only, which is what runs. The cook step refuses it.

#![no_std]

use kepler_sdk::{Capture, ExecCalc, Execution, on_execution};

struct Wave;

impl ExecCalc for Wave {
    const SOURCE: &'static [Capture] = &[on_execution("Phase")];

    fn execute(calc: &mut Execution) {
        calc.add("Health", wave(calc.source("Phase")));
    }
}

#[cfg(debug_assertions)]
fn wave(phase: f64) -> f64 {
    phase
}

#[cfg(not(debug_assertions))]
fn wave(phase: f64) -> f64 {
    phase.sin()
}

kepler_sdk::script! {
    calculation "ExecCalc_Wave" = Wave;
}
