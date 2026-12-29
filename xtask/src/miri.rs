//! Runs unit tests under miri, which stops at undefined behavior and at memory that is never freed.
//! It is slow and needs a nightly toolchain, so it runs at night.

use std::{path::Path, process::Command};

use crate::{
    Result, planted,
    run::{command, read, show_command},
    unsafes::{self, Check},
};

fn miri(args: &[&str]) -> Command {
    let mut command = command("cargo", &[&format!("+{}", planted::NIGHTLY), "miri"]);
    command.args(args);
    command
}

/// Tests each crate with a file that `gates/rules/unsafe.txt` gives to miri. Safe code needs no
/// miri, and a crate with C++, such as Jolt, is for the sanitizers.
pub fn run() -> Result {
    planted::install(&["miri", "rust-src"], &[])?;
    catches_planted_bugs()?;
    let list = unsafes::parse(&read(unsafes::LIST)?)?;
    let crates = unsafes::crates(&list, Check::Miri, Path::new("."));
    if crates.is_empty() {
        println!("no file in {} is for miri", unsafes::LIST);
    }
    for folder in &crates {
        let manifest = format!("{folder}/Cargo.toml");
        // Only the unit tests: miri is about 100 times slower, and the large tests of a crate
        // would take hours.
        let args = ["test", "--locked", "--manifest-path", &manifest, "--lib"];
        show_command(&mut miri(&args))
            .map_err(|e| format!("{e}\nmiri found undefined behavior or a leak in {folder}"))?;
    }
    println!("miri finds nothing in {} crates", crates.len());
    Ok(())
}

const PLANTED: &str = r"
#[test]
fn reads_past_the_end() {
    let bytes = vec![1u8, 2];
    // SAFETY: none, on purpose.
    let past = unsafe { *bytes.as_ptr().add(2) };
    assert!(past < 255 || past == 255);
}

#[test]
fn leaks() {
    std::mem::forget(Box::new([1u8; 64]));
}
";

fn catches_planted_bugs() -> Result {
    let folder = planted::write("planted-miri", &[("src/lib.rs", PLANTED)])?;
    for (test, bug, says) in [
        (
            "reads_past_the_end",
            "a read past the end",
            "Undefined Behavior",
        ),
        ("leaks", "a leak", "memory leaked"),
    ] {
        let mut test = miri(&["test", "--lib", "--", "--exact", test]);
        test.current_dir(&folder)
            .env("CARGO_TARGET_DIR", folder.join("target"));
        planted::must_catch(bug, &mut test, &[says])?;
    }
    Ok(())
}
