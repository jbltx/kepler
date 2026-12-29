//! A nightly gate first runs on a small crate with a bug on purpose, and must fail on it. A gate
//! that quietly stopped checking, such as after a new toolchain or a lost flag, would stay green
//! forever.

use std::{fs, path::PathBuf, process::Command};

use crate::{
    Result,
    run::{show, target},
};

/// The toolchain of the nightly gates: miri and the sanitizers exist only there. A new one may
/// find new problems, so it moves on purpose.
pub const NIGHTLY: &str = "nightly-2026-12-15";

/// Installs the nightly toolchain with these parts, if it isn't there yet.
pub fn install(components: &[&str], targets: &[&str]) -> Result {
    let mut args = vec!["toolchain", "install", NIGHTLY, "--profile", "minimal"];
    for component in components {
        args.extend(["--component", component]);
    }
    for target in targets {
        args.extend(["--target", target]);
    }
    show("rustup", &args)
}

/// Writes a crate of its own, outside our workspace, and returns its folder.
pub fn write(name: &str, files: &[(&str, &str)]) -> Result<PathBuf> {
    let folder = target()?.join("tmp").join(name);
    let _ = fs::remove_dir_all(&folder);
    let manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n\
         # Not a member of ours.\n[workspace]\n"
    );
    let all = [("Cargo.toml", manifest.as_str())].into_iter();
    for (file, text) in all.chain(files.iter().copied()) {
        let path = folder.join(file);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(folder)
}

/// Runs a gate's command on a planted bug. It must fail and say all that is `expected`.
pub fn must_catch(bug: &str, command: &mut Command, expected: &[&str]) -> Result {
    let shown = format!("{command:?}").replace('"', "");
    println!("$ {shown}");
    let out = command
        .output()
        .map_err(|e| format!("can't run {shown}: {e}"))?;
    let said = String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned();
    judge(bug, out.status.success(), &said, expected)
}

pub fn judge(bug: &str, passed: bool, said: &str, expected: &[&str]) -> Result {
    if !passed && expected.iter().all(|e| said.contains(e)) {
        println!("caught on purpose: {bug}");
        return Ok(());
    }
    Err(format!(
        "{said}\nThe gate no longer catches {bug}: it should fail and say \"{}\". Fix the gate \
         before you trust it on our code.",
        expected.join("\" and \"")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gate_must_fail_on_the_bug_and_say_why() {
        let leak = "LeakSanitizer: detected memory leaks";
        let expected = &[leak];
        let said = format!("==1==ERROR: {leak}\n");
        assert_eq!(judge("a leak", false, &said, expected), Ok(()));
        // Green, or red for another reason, means the gate is blind.
        let why = judge("a leak", true, &said, expected).unwrap_err();
        assert!(why.contains("no longer catches a leak"), "{why}");
        assert!(judge("a leak", false, "error: linking failed", expected).is_err());
    }

    /// A nightly gate that no job runs would never catch anything.
    #[test]
    fn the_nightly_run_has_both_gates() {
        let nightly = include_str!("../../.github/workflows/nightly.yml");
        for gate in ["miri", "sanitizers"] {
            let run = format!("run: cargo xtask {gate}\n");
            assert!(nightly.contains(&run), "no `{}` in nightly.yml", run.trim());
        }
    }

    #[test]
    fn a_planted_crate_is_not_ours() {
        let folder = write("planted-test", &[("src/lib.rs", "")]).unwrap();
        let manifest = fs::read_to_string(folder.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("[workspace]"), "{manifest}");
        assert!(folder.join("src/lib.rs").exists());
    }
}
