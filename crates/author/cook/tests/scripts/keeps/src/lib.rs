//! Keeps a count in a `static`, which a snapshot misses. The cook step refuses it.

#![no_std]

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use kepler_sdk::{ExecCalc, Execution};

static HITS: AtomicU32 = AtomicU32::new(0);

struct Count;

impl ExecCalc for Count {
    fn execute(calc: &mut Execution) {
        let hits = HITS.fetch_add(1, Relaxed);
        calc.add("Health", -f64::from(hits));
    }
}

kepler_sdk::script! {
    calculation "ExecCalc_Count" = Count;
}
