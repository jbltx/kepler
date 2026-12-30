//! The soak gate: 30 minutes of arena between a server and two clients over `kepler-netsim`, run as
//! fast as the machine allows. The live heap may not grow after a warm-up, and the allocations and
//! packets per tick may not rise. Each is counted, not timed. See `crates/net/client/tests/soak.rs`,
//! and its limits in `gates/baselines/soak.json`.

use crate::{Result, run::show};

/// A build for speed: in a debug build the ticks of 30 minutes take minutes.
const ARGS: [&str; 10] = [
    "test",
    "--release",
    "--locked",
    "-p",
    "kepler-client",
    "--test",
    "soak",
    "--",
    "--ignored",
    "--nocapture",
];

pub fn check() -> Result {
    show("cargo", &ARGS)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The test that the gate runs is there, and ignored, so that the debug tests skip it.
    #[test]
    fn the_soak_test_is_there_and_ignored() {
        let test = include_str!("../../crates/net/client/tests/soak.rs");
        assert!(
            test.contains("#[ignore = "),
            "the soak runs in every debug build"
        );
        assert!(test.contains("gates/baselines/soak.json"));
        assert!(ARGS.contains(&"--ignored") && ARGS.contains(&"--release"));
    }
}
