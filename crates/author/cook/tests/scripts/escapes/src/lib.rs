//! Brings in a `static` from a file outside its source folder. The cook step refuses it.

#![no_std]

use kepler_sdk::{ExecCalc, Execution};

#[path = "../outside.rs"]
mod outside;

struct Count;

impl ExecCalc for Count {
    fn execute(calc: &mut Execution) {
        calc.add("Health", -f64::from(outside::hit()));
    }
}

kepler_sdk::script! {
    calculation "ExecCalc_Count" = Count;
}
