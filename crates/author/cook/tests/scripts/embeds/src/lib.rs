//! Embeds a text that has the words `static` and `clippy`. The text is data, so the cook step takes
//! it.

#![no_std]

use kepler_sdk::{ExecCalc, Execution};

const LINES: &str = include_str!("../lines.txt");

struct Lines;

impl ExecCalc for Lines {
    fn execute(calc: &mut Execution) {
        for _ in LINES.lines() {
            calc.add("Health", -1.0);
        }
    }
}

kepler_sdk::script! {
    calculation "ExecCalc_Lines" = Lines;
}
