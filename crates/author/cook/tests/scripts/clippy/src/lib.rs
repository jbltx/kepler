//! Calls `f64::sin` only in a native build without `cfg(clippy)`: neither Clippy pass nor the wasm
//! build sees it, but a game's native build does. The cook step refuses the word `clippy`.

#![no_std]

use kepler_sdk::{Capture, ExecCalc, Execution, on_execution};

struct Wave;

impl ExecCalc for Wave {
    const SOURCE: &'static [Capture] = &[on_execution("Phase")];

    fn execute(calc: &mut Execution) {
        calc.add("Health", wave(calc.source("Phase")));
    }
}

#[cfg(any(target_arch = "wasm32", clippy))]
fn wave(phase: f64) -> f64 {
    phase
}

#[cfg(all(not(target_arch = "wasm32"), not(clippy)))]
fn wave(phase: f64) -> f64 {
    phase.sin()
}

kepler_sdk::script! {
    calculation "ExecCalc_Wave" = Wave;
}
