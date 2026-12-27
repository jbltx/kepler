//! Calls `f64::sin`, which platforms compute differently. The cook step refuses it.

#![no_std]

use kepler_sdk::{Capture, ExecCalc, Execution, on_execution};

struct Wave;

impl ExecCalc for Wave {
    const SOURCE: &'static [Capture] = &[on_execution("Phase")];

    fn execute(calc: &mut Execution) {
        let wave = calc.source("Phase").sin();
        calc.add("Health", wave);
    }
}

kepler_sdk::script! {
    calculation "ExecCalc_Wave" = Wave;
}
