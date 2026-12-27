//! Has everything in it that could show its folder: panics, `file!()`, the place of a caller and
//! the hash of a type. The cook step gives the same bytes wherever this folder is.

#![no_std]

mod part;

use core::{any::TypeId, panic::Location};

use kepler_sdk::{ExecCalc, Execution};

struct Panics;

impl ExecCalc for Panics {
    fn execute(calc: &mut Execution) {
        let place = Location::caller();
        assert!(!place.file().is_empty(), "no file at {place}");
        calc.add("Health", f64::from(place.line()));
        calc.add("Health", part::length(file!()));
        if TypeId::of::<Panics>() < TypeId::of::<Execution>() {
            calc.add("Health", 1.0);
        }
    }
}

kepler_sdk::script! {
    calculation "ExecCalc_Panics" = Panics;
}
