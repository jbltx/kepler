//! Runs the tests of the crates that call into C, C++ or generated machine code with
//! AddressSanitizer, which stops at a bad read or write. Its LeakSanitizer then fails a test
//! program that never freed some memory. The C++ of Jolt is built with it too. It needs a nightly
//! toolchain and a build of its own, so it runs at night.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
};

use crate::{
    Result, planted,
    run::{command, output, read, show_command, target},
};

/// The leaks that it accepts.
pub const LEAKS: &str = "gates/rules/leaks.txt";

/// The crates whose tests it runs, by folder: Jolt, and wasmtime with the scripts of `sdk`'s tests.
/// A file that `gates/rules/unsafe.txt` gives to the sanitizers must be in one.
pub const CRATES: &[&str] = &["crates/sim/physics", "crates/sim/script", "sdk"];

/// What a crate needs so that the tests reach its foreign code.
fn features(folder: &str) -> &'static str {
    match folder {
        "crates/sim/script" => "wasm",
        _ => "",
    }
}

/// Whether the tests of a crate build its runtime for a browser, whose C++ needs the wasi-sdk.
/// `sdk/tests/runtime.rs` looks for it in `WASI_SDK_PATH`, or in the cache that a machine of CI
/// doesn't have.
fn needs_wasi_sdk(folder: &str) -> bool {
    folder == "sdk"
}

const FLAGS: &str = "-fsanitize=address -fno-omit-frame-pointer";

/// The program that turns the addresses of a report into function names.
const SYMBOLIZER: &str = "llvm-symbolizer";

/// The symbolizer that the sanitizers get: the one in `ASAN_SYMBOLIZER_PATH`, else the first on
/// `PATH`. Without one, a report names no function, so no line of `leaks.txt` matches and each
/// accepted leak fails the run as if it were new. A relative path is made absolute from `here`:
/// the tests run in other folders, where it would name nothing.
fn symbolizer(
    given: Option<OsString>,
    path: Option<OsString>,
    here: &Path,
    is_file: impl Fn(&Path) -> bool,
) -> Result<PathBuf> {
    if let Some(given) = given.filter(|g| !g.is_empty()) {
        let given = here.join(given);
        return if is_file(&given) {
            Ok(given)
        } else {
            Err(format!(
                "ASAN_SYMBOLIZER_PATH names {}, which is no file",
                given.display()
            ))
        };
    }
    let found = path
        .iter()
        .flat_map(std::env::split_paths)
        .map(|folder| here.join(folder).join(SYMBOLIZER))
        .find(|candidate| is_file(candidate));
    found.ok_or_else(|| {
        format!(
            "no {SYMBOLIZER} on PATH, and no ASAN_SYMBOLIZER_PATH. Without it the reports of the \
             sanitizers name no function, so no line of {LEAKS} matches and each accepted leak \
             fails. Install it, such as with `sudo apt-get install llvm`, or set \
             ASAN_SYMBOLIZER_PATH to it"
        )
    })
}

/// `cargo test` with AddressSanitizer in Rust and in C and C++.
fn sanitized(args: &[&str], symbolizer: &Path) -> Result<Command> {
    let host = output("rustc", &["-vV"])?;
    let host = host.lines().find_map(|l| l.strip_prefix("host: "));
    let host = host.ok_or("rustc names no host")?;
    let mut command = command("cargo", &[&format!("+{}", planted::NIGHTLY), "test"]);
    // Every flag is for this target only. Build scripts, which have no sanitizer, and the scripts
    // that tests build for wasm32 stay as they are.
    let under = host.replace('-', "_");
    command
        .args(["--target", host])
        .args(args)
        .env(
            format!("CARGO_TARGET_{}_RUSTFLAGS", under.to_uppercase()),
            "-Zsanitizer=address -Cforce-frame-pointers=yes",
        )
        // GCC's sanitizer runtime is another one than Rust's, which comes from LLVM.
        .env(format!("CC_{under}"), "clang")
        .env(format!("CXX_{under}"), "clang++")
        .env(format!("CFLAGS_{under}"), FLAGS)
        .env(format!("CXXFLAGS_{under}"), FLAGS)
        .env("ASAN_OPTIONS", "detect_leaks=1:symbolize=1")
        .env("ASAN_SYMBOLIZER_PATH", symbolizer)
        .env("RUST_BACKTRACE", "0");
    Ok(command)
}

pub fn run() -> Result {
    // Before the long build, so that a missing tool doesn't look like a leak at the end.
    let symbolizer = symbolizer(
        std::env::var_os("ASAN_SYMBOLIZER_PATH"),
        std::env::var_os("PATH"),
        &std::env::current_dir().map_err(|e| format!("no current folder: {e}"))?,
        Path::is_file,
    )?;
    println!("symbolizer: {}", symbolizer.display());
    // Also before it: the first run downloads it.
    let wasi_sdk = crate::tools::wasi_sdk()?;
    // The tests of `sdk` build scripts for wasm32, with the same toolchain.
    planted::install(&[], &["wasm32-unknown-unknown"])?;
    catches_planted_bugs(&symbolizer)?;
    // Its own folder: nothing in it fits a normal build.
    let folder = target()?.join("sanitizers");
    let accepted = write_suppressions(&read(LEAKS)?, &folder)?;
    for crate_folder in CRATES {
        let manifest = format!("{crate_folder}/Cargo.toml");
        let mut args = vec!["--locked", "--manifest-path", &manifest, "--lib", "--tests"];
        let features = features(crate_folder);
        if !features.is_empty() {
            args.extend(["--features", features]);
        }
        let mut test = sanitized(&args, &symbolizer)?;
        test.env("CARGO_TARGET_DIR", &folder).env(
            "LSAN_OPTIONS",
            format!("suppressions={}", accepted.display()),
        );
        if needs_wasi_sdk(crate_folder) {
            test.env("WASI_SDK_PATH", &wasi_sdk);
        }
        show_command(&mut test).map_err(|e| {
            format!(
                "{e}\nThe tests of {crate_folder} failed with the sanitizers. A report of \
                 AddressSanitizer or LeakSanitizer starts with `==<process>==ERROR` above"
            )
        })?;
    }
    println!("the sanitizers find nothing in {}", CRATES.join(", "));
    Ok(())
}

/// Turns the list into a file for LeakSanitizer, and returns its path.
fn write_suppressions(list: &str, folder: &Path) -> Result<PathBuf> {
    let text = suppressions(list)?;
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let path = folder.join("leaks.supp");
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// `leak:<function>` for each line `<function> # <reason>`.
fn suppressions(list: &str) -> Result<String> {
    let mut text = String::new();
    for line in list
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let function = line.split_once(" # ").and_then(|(function, reason)| {
            let function = function.trim();
            let one_word = !function.is_empty() && !function.contains(char::is_whitespace);
            (one_word && !reason.trim().is_empty()).then_some(function)
        });
        let function =
            function.ok_or_else(|| format!("{LEAKS}: not `<function> # <reason>`: {line}"))?;
        text.push_str(&format!("leak:{function}\n"));
    }
    Ok(text)
}

/// Built like Jolt: by the C++ compiler in `CXX_<target>`, with the flags in `CXXFLAGS_<target>`.
const BUILD: &str = r#"
use std::{env, path::PathBuf, process::Command};

fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let under = env::var("TARGET").unwrap().replace('-', "_");
    let flags = env::var(format!("CXXFLAGS_{under}")).unwrap_or_default();
    let object = out.join("planted.o");
    let compiler = env::var(format!("CXX_{under}")).unwrap_or("c++".into());
    let mut compile = Command::new(compiler);
    compile.args(flags.split_whitespace()).args(["-c", "planted.cpp", "-o"]).arg(&object);
    assert!(compile.status().unwrap().success());
    let library = out.join("libplanted.a");
    assert!(Command::new("ar").arg("crs").arg(library).arg(&object).status().unwrap().success());
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=planted");
    println!("cargo:rustc-link-lib=stdc++");
    println!("cargo:rerun-if-changed=planted.cpp");
}
"#;

const CPP: &str = r#"
extern "C" void planted_leak() {
    int* volatile kept = new int[16]();
    kept = nullptr;
}

extern "C" int planted_overflow(int at) {
    int* all = new int[4]();
    int value = all[at];
    delete[] all;
    return value;
}
"#;

const TESTS: &str = r"
unsafe extern {
    safe fn planted_leak();
    safe fn planted_overflow(at: i32) -> i32;
}

#[test]
fn leaks_in_cpp() {
    planted_leak();
}

#[test]
fn reads_past_the_end_in_cpp() {
    assert!(planted_overflow(4) >= i32::MIN);
}

#[test]
fn leaks_in_rust() {
    std::mem::forget(vec![1u8; 64]);
}
";

const LEAK: &str = "LeakSanitizer: detected memory leaks";

/// Each planted test, the bug in it, and all that the report must say.
const PLANTED: &[(&str, &str, &[&str])] = &[
    // A suppression in `leaks.txt` matches a function by name, so the report must name it. The
    // name alone could come from another error in that function.
    (
        "leaks_in_cpp",
        "a leak in C++, with the name of the function",
        &[LEAK, "in planted_leak"],
    ),
    (
        "reads_past_the_end_in_cpp",
        "a read past the end in C++",
        &["heap-buffer-overflow"],
    ),
    ("leaks_in_rust", "a leak in Rust", &[LEAK]),
];

fn catches_planted_bugs(symbolizer: &Path) -> Result {
    let folder = planted::write(
        "planted-sanitizers",
        &[
            ("build.rs", BUILD),
            ("planted.cpp", CPP),
            ("src/lib.rs", TESTS),
        ],
    )?;
    for &(test, bug, says) in PLANTED {
        let mut run = sanitized(&["--lib", "--", "--exact", test], symbolizer)?;
        run.current_dir(&folder)
            .env("CARGO_TARGET_DIR", folder.join("target"));
        planted::must_catch(bug, &mut run, says)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_accepted_leak_needs_a_reason() {
        let list = "# A comment.\n\na::b # Why.\nc # Why not.\n";
        assert_eq!(suppressions(list), Ok("leak:a::b\nleak:c\n".into()));
        for bad in ["a::b", "a::b # ", " # Why.", "a b # Why."] {
            assert!(suppressions(bad).is_err(), "{bad}");
        }
        let ours = std::fs::read_to_string(
            Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
                .join("..")
                .join(LEAKS),
        );
        suppressions(&ours.unwrap()).unwrap();
    }

    #[test]
    fn only_the_tests_of_sdk_get_the_wasi_sdk() {
        let given: Vec<_> = CRATES.iter().filter(|c| needs_wasi_sdk(c)).collect();
        assert_eq!(given, [&"sdk"]);
    }

    #[test]
    fn it_refuses_to_run_without_a_symbolizer() {
        let path = || Some(std::env::join_paths(["/a", "/b"]).unwrap());
        let only = |file: &'static str| move |p: &Path| p == Path::new(file);
        let here = Path::new("/h");
        // The first one on PATH.
        assert_eq!(
            symbolizer(None, path(), here, only("/b/llvm-symbolizer")),
            Ok("/b/llvm-symbolizer".into())
        );
        // An empty variable is no choice.
        assert_eq!(
            symbolizer(Some("".into()), path(), here, only("/a/llvm-symbolizer")),
            Ok("/a/llvm-symbolizer".into())
        );
        // The one that it was given, even if PATH has another.
        assert_eq!(
            symbolizer(Some("/c/s".into()), path(), here, |p| p.starts_with("/")),
            Ok("/c/s".into())
        );
        let given = symbolizer(
            Some("/c/s".into()),
            path(),
            here,
            only("/a/llvm-symbolizer"),
        );
        assert!(given.unwrap_err().contains("/c/s"));
        for path in [path(), None] {
            let none = symbolizer(None, path, here, |_| false).unwrap_err();
            assert!(
                none.contains("llvm-symbolizer") && none.contains(LEAKS),
                "{none}"
            );
        }
    }

    #[test]
    fn a_relative_symbolizer_becomes_absolute() {
        let here = Path::new("/h");
        let only = |file: &'static str| move |p: &Path| p == Path::new(file);
        assert_eq!(
            symbolizer(Some("bin/s".into()), None, here, only("/h/bin/s")),
            Ok("/h/bin/s".into())
        );
        let path = Some(std::env::join_paths(["/a", "tools"]).unwrap());
        assert_eq!(
            symbolizer(None, path, here, only("/h/tools/llvm-symbolizer")),
            Ok("/h/tools/llvm-symbolizer".into())
        );
    }

    #[test]
    fn the_planted_leak_in_cpp_must_be_reported_as_a_leak() {
        let (_, _, says) = PLANTED.iter().find(|p| p.0 == "leaks_in_cpp").unwrap();
        assert!(says.contains(&LEAK) && says.contains(&"in planted_leak"));
        // Another error in that function names it too.
        let overflow =
            "==1==ERROR: AddressSanitizer: heap-buffer-overflow\n    #1 in planted_leak\n";
        assert!(planted::judge("a leak", false, overflow, says).is_err());
        let leak = format!("==1==ERROR: {LEAK}\n    #1 in planted_leak\n");
        assert_eq!(planted::judge("a leak", false, &leak, says), Ok(()));
    }
}
