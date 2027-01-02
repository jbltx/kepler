//! The soak gate: 30 minutes of rounds of the test game between a server and two clients over `kepler-netsim`, run as
//! fast as the machine allows. The live heap may not grow after a warm-up, and the allocations and
//! packets per tick may not rise. Each is counted, not timed. See `crates/net/client/tests/soak.rs`,
//! and its limits in `gates/baselines/soak.json`. Then the same for 30 minutes of a project through
//! `kepler-runtime`, with the same check: see `crates/net/client/tests/project_soak.rs`.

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

/// The soak of a project, by its name alone: the file includes the test game's soak too.
const PROJECT: &str = "thirty_minutes_of_a_project_online_leak_nothing_and_get_no_slower";

const PROJECT_ARGS: [&str; 12] = [
    "test",
    "--release",
    "--locked",
    "-p",
    "kepler-client",
    "--test",
    "project_soak",
    "--",
    "--ignored",
    "--nocapture",
    "--exact",
    PROJECT,
];

/// The test's shorter run, for a look by hand. The gate always runs the whole 30 minutes.
const TICKS_VAR: &str = "KEPLER_SOAK_TICKS";

fn soak(args: &[&str]) -> Command {
    let mut soak = command("cargo", args);
    soak.env_remove(TICKS_VAR);
    soak
}

pub fn check() -> Result {
    show_command(&mut soak(&ARGS))?;
    show_command(&mut soak(&PROJECT_ARGS))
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

        let project = include_str!("../../crates/net/client/tests/project_soak.rs");
        let ignored = format!(
            "#[ignore = \"minutes in a debug build: cargo xtask soak runs it\"]\nfn {PROJECT}()"
        );
        assert!(project.contains(&ignored), "no ignored test {PROJECT}");
        assert!(project.contains("LIMITS") && project.contains(&format!("\"{TICKS_VAR}\"")));
        assert!(PROJECT_ARGS.contains(&"--ignored") && PROJECT_ARGS.contains(&"--release"));
    }

    /// Somebody's shorter run in the environment doesn't shorten the gate's.
    #[test]
    fn the_gate_runs_every_tick() {
        for args in [&ARGS[..], &PROJECT_ARGS[..]] {
            let soak = soak(args);
            let removed = soak
                .get_envs()
                .any(|(name, value)| name == TICKS_VAR && value.is_none());
            assert!(removed, "the gate passes {TICKS_VAR} on to the soak");
        }
    }
}
