//! The soak gate: 30 minutes of rounds of the test game between a server and two clients over `kepler-netsim`, run as
//! fast as the machine allows. The live heap may not grow after a warm-up, and the allocations and
//! packets per tick may not rise. Each is counted, not timed. See `crates/net/client/tests/soak.rs`,
//! and its limits in `gates/baselines/soak.json`.

use std::process::Command;

use crate::{
    Result,
    run::{command, show_command},
};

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

/// The test's shorter run, for a look by hand. The gate always runs the whole 30 minutes.
const TICKS_VAR: &str = "KEPLER_SOAK_TICKS";

fn soak() -> Command {
    let mut soak = command("cargo", &ARGS);
    soak.env_remove(TICKS_VAR);
    soak
}

pub fn check() -> Result {
    show_command(&mut soak())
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
        assert!(test.contains(&format!("\"{TICKS_VAR}\"")));
    }

    /// Somebody's shorter run in the environment doesn't shorten the gate's.
    #[test]
    fn the_gate_runs_every_tick() {
        let soak = soak();
        let removed = soak
            .get_envs()
            .any(|(name, value)| name == TICKS_VAR && value.is_none());
        assert!(removed, "the gate passes {TICKS_VAR} on to the soak");
    }
}
