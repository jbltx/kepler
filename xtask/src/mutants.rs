//! Mutation testing of the simulation code that a change touches.
//!
//! `cargo-mutants` changes each touched line in small ways, such as `<` to `<=`, and runs the tests
//! of its crate. A test that still passes checks too little, so the gate fails with the mutation.
//! It has no baseline: the bar is already the strictest one, no mutant survives.
//!
//! Only lines in `crates/sim` count, and only those that differ from where the branch left `main`.
//! The mutants run in the checkout itself, to reuse its build: a copy would build Jolt again.

use std::path::Path;

use crate::{
    Result,
    run::{command, output, read, show_command, target},
};

/// The version to install, in a folder of its own, if it isn't there yet.
const VERSION: &str = "27.1.0";

/// Mutants that change nothing a test could see, with the reason for each.
pub const EXCEPTIONS: &str = "gates/rules/equivalent-mutants.txt";

/// The code the gate mutates. In git's pathspecs, `*` also matches `/`.
const SIM: &str = "crates/sim/*.rs";

/// Set by CI: what the change is compared with, such as `HEAD^1`.
const BASE: &str = "KEPLER_DIFF_BASE";

/// A mutant that no test caught.
#[derive(Debug, PartialEq, Eq)]
struct Missed<'a> {
    file: &'a str,
    /// Line and column, such as `147:15`.
    at: String,
    /// Such as `replace < with <= in check_contacts`.
    mutation: &'a str,
}

/// Lines from cargo-mutants' `missed.txt`: `file:line:column: mutation`.
fn missed(text: &str) -> Result<Vec<Missed<'_>>> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let mut parts = line.splitn(4, ':');
            let (Some(file), Some(row), Some(column), Some(mutation)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return Err(format!("cargo-mutants wrote a line we can't read: {line}"));
            };
            Ok(Missed {
                file,
                at: format!("{row}:{column}"),
                mutation: mutation.trim(),
            })
        })
        .collect()
}

/// The exceptions, as file and mutation. Lines move, so an exception doesn't name one.
fn exceptions(text: &str) -> Result<Vec<(&str, &str)>> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|line| {
            let wrong = |what: &str| format!("{EXCEPTIONS}: {what}: {line}");
            let (what, why) = line.split_once(" # ").ok_or_else(|| wrong("no reason"))?;
            if why.trim().is_empty() {
                return Err(wrong("no reason"));
            }
            let (file, mutation) = what
                .trim()
                .split_once(' ')
                .ok_or_else(|| wrong("no mutation"))?;
            Ok((file, mutation.trim()))
        })
        .collect()
}

/// Fails with each mutant that survived and isn't an exception.
fn judge(missed: &[Missed], exceptions: &[(&str, &str)]) -> Result {
    let survived: Vec<String> = missed
        .iter()
        .filter(|m| !exceptions.contains(&(m.file, m.mutation)))
        .map(|m| format!("{}:{}: {}", m.file, m.at, m.mutation))
        .collect();
    if survived.is_empty() {
        return Ok(());
    }
    Err(format!(
        "no test failed with these changes, so the tests check too little:\n  {}\n\
         Add a test that fails with each one. If one changes nothing that a test could see, add it \
         to {EXCEPTIONS} with the reason.",
        survived.join("\n  ")
    ))
}

/// Where the change starts: what CI says, or where this branch left `main`.
fn base() -> Result<String> {
    if let Ok(base) = std::env::var(BASE) {
        return output(
            "git",
            &["rev-parse", "--verify", &format!("{base}^{{commit}}")],
        );
    }
    output("git", &["merge-base", "HEAD", "origin/main"]).map_err(|e| {
        format!("can't find where this branch left `main`: run `git fetch origin main`, or set {BASE}\n{e}")
    })
}

/// The program, installed in the shared cache the first time.
fn program() -> Result<String> {
    let root = crate::tools::cache()?.join(format!("cargo-mutants-{VERSION}"));
    let program = root
        .join("bin")
        .join(format!("cargo-mutants{}", std::env::consts::EXE_SUFFIX));
    if !program.exists() {
        let root_arg = root.display().to_string();
        let crate_arg = format!("cargo-mutants@{VERSION}");
        let install = [
            "install", "--locked", "--quiet", "--root", &root_arg, &crate_arg,
        ];
        show_command(&mut command("cargo", &install))?;
    }
    Ok(program.display().to_string())
}

/// Mutates the changed lines of `crates/sim` and fails if a test misses one.
pub fn check() -> Result {
    // A broken file fails even when there is nothing to mutate.
    let allowed = read(EXCEPTIONS)?;
    let allowed = exceptions(&allowed)?;

    let base = base()?;
    // Against the working tree, so that a gate before a commit sees the change too.
    let diff = output(
        "git",
        &[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-renames",
            "--diff-filter=AM",
            &base,
            "--",
            SIM,
        ],
    )?;
    if diff.is_empty() {
        println!("no simulation code changed since {base}");
        return Ok(());
    }
    let folder = target()?.join("mutants");
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let file = folder.join("change.diff");
    std::fs::write(&file, format!("{diff}\n")).map_err(|e| format!("{}: {e}", file.display()))?;
    // An old list would pass for a new one.
    let out = folder.join("mutants.out");
    let _ = std::fs::remove_dir_all(&out);

    let program = program()?;
    let mut mutants = command(&program, &["mutants", "--no-config", "--in-place"]);
    mutants
        .arg("--in-diff")
        .arg(&file)
        .arg("--output")
        .arg(&folder);
    println!("$ cargo mutants --in-place --in-diff {}", file.display());
    let status = mutants
        .status()
        .map_err(|e| format!("can't run cargo-mutants: {e}"))?;
    // 2 is a missed mutant and 3 a timeout, which a test caught by never ending.
    if !matches!(status.code(), Some(0 | 2 | 3)) {
        return Err(format!("cargo-mutants failed: {status}"));
    }
    judge(&missed(&missed_text(&out)?)?, &allowed)
}

fn missed_text(out: &Path) -> Result<String> {
    let file = out.join("missed.txt");
    if !out.exists() {
        // No mutant in the diff, such as a change to comments only.
        return Ok(String::new());
    }
    read(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHYSICS: &str = "crates/sim/physics/src/jolt/state.rs";

    #[test]
    fn reads_what_cargo_mutants_missed() {
        let text = format!(
            "{PHYSICS}:147:15: replace < with <= in check_contacts\n\
             crates/sim/spatial/src/lib.rs:228:9: replace <impl Part for Regions>::take_touched -> bool with true\n"
        );
        assert_eq!(
            missed(&text).unwrap(),
            [
                Missed {
                    file: PHYSICS,
                    at: "147:15".into(),
                    mutation: "replace < with <= in check_contacts",
                },
                Missed {
                    file: "crates/sim/spatial/src/lib.rs",
                    at: "228:9".into(),
                    mutation: "replace <impl Part for Regions>::take_touched -> bool with true",
                },
            ]
        );
        assert_eq!(missed("").unwrap(), []);
        assert!(missed("crates/sim/a.rs: replace").is_err());
    }

    #[test]
    fn each_exception_has_a_reason() {
        let text = format!(
            "# A comment.\n\n{PHYSICS} replace < with <= in check_contacts # Both find the same contact.\n"
        );
        assert_eq!(
            exceptions(&text).unwrap(),
            [(PHYSICS, "replace < with <= in check_contacts")]
        );
        for line in [
            format!("{PHYSICS} replace < with <= in check_contacts"),
            format!("{PHYSICS} replace < with <= in check_contacts # "),
            format!("{PHYSICS} # Why."),
        ] {
            assert!(exceptions(&line).is_err(), "{line}");
        }
    }

    #[test]
    fn a_surviving_mutant_fails_with_its_place() {
        let text = format!(
            "{PHYSICS}:147:15: replace < with <= in check_contacts\n\
             {PHYSICS}:161:23: replace += with *= in check_contacts\n"
        );
        let missed = missed(&text).unwrap();
        let why = judge(&missed, &[]).unwrap_err();
        assert!(
            why.contains(&format!(
                "{PHYSICS}:147:15: replace < with <= in check_contacts"
            )),
            "{why}"
        );
        assert!(
            why.contains(&format!("{PHYSICS}:161:23: replace += with *=")),
            "{why}"
        );

        let allowed = [
            (PHYSICS, "replace < with <= in check_contacts"),
            (PHYSICS, "replace += with *= in check_contacts"),
        ];
        assert_eq!(judge(&missed, &allowed), Ok(()));
        // An exception counts only for its own file.
        let elsewhere = [("crates/sim/ecs/src/lib.rs", allowed[0].1), allowed[1]];
        let why = judge(&missed, &elsewhere).unwrap_err();
        assert!(why.contains(":147:") && !why.contains(":161:"), "{why}");
    }
}
