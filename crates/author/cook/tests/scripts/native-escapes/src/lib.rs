//! Brings in a `static` from a file outside its source folder, in a native build only. The cook
//! step refuses it.

#![no_std]

use kepler_sdk::{ExecCalc, Execution};

#[cfg(not(target_arch = "wasm32"))]
#[path = "../outside.rs"]
mod outside;

struct Count;

impl ExecCalc for Count {
    fn execute(calc: &mut Execution) {
        #[cfg(not(target_arch = "wasm32"))]
        calc.add("Health", -f64::from(outside::hit()));
        #[cfg(target_arch = "wasm32")]
        calc.add("Health", -1.0);
    }
}

kepler_sdk::script! {
    calculation "ExecCalc_Count" = Count;
}
