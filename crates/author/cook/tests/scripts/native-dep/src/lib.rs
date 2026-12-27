//! Depends on another crate than the SDK, in a native build only. The cook step refuses it.

#![no_std]

use kepler_sdk::{ExecCalc, Execution};

struct Hit;

impl ExecCalc for Hit {
    fn execute(calc: &mut Execution) {
        calc.add("Health", -1.0);
    }
}

kepler_sdk::script! {
    calculation "ExecCalc_Hit" = Hit;
}
