//! Runs Clippy with the rules of `crates/sim` on code that breaks them. Clippy only warns about a
//! name in `clippy.toml` that doesn't exist, so a typo there would turn a rule off.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Ways to ask the machine something, each in a function of its own.
const CALLS: [&str; 46] = [
    r#"std::fs::File::open("a")"#,
    "std::fs::OpenOptions::new()",
    "std::fs::DirBuilder::new()",
    r#"std::fs::read("a")"#,
    r#"std::fs::read_to_string("a")"#,
    r#"std::fs::write("a", "b")"#,
    r#"std::fs::exists("a")"#,
    r#"std::fs::metadata("a")"#,
    r#"std::fs::symlink_metadata("a")"#,
    r#"std::fs::read_dir("a")"#,
    r#"std::fs::read_link("a")"#,
    r#"std::fs::canonicalize("a")"#,
    r#"std::fs::copy("a", "b")"#,
    r#"std::fs::rename("a", "b")"#,
    r#"std::fs::hard_link("a", "b")"#,
    "std::fs::set_permissions::<&str>",
    r#"std::fs::create_dir("a")"#,
    r#"std::fs::create_dir_all("a")"#,
    r#"std::fs::remove_file("a")"#,
    r#"std::fs::remove_dir("a")"#,
    r#"std::fs::remove_dir_all("a")"#,
    r#"std::path::Path::new("a").exists()"#,
    r#"std::path::PathBuf::from("a").exists()"#,
    r#"std::path::Path::new("a").try_exists()"#,
    r#"std::path::Path::new("a").is_file()"#,
    r#"std::path::Path::new("a").is_dir()"#,
    r#"std::path::Path::new("a").is_symlink()"#,
    r#"std::path::Path::new("a").metadata()"#,
    r#"std::path::Path::new("a").symlink_metadata()"#,
    r#"std::path::Path::new("a").read_dir()"#,
    r#"std::path::Path::new("a").read_link()"#,
    r#"std::path::Path::new("a").canonicalize()"#,
    r#"std::path::absolute("a")"#,
    r#"std::env::var("a")"#,
    "std::env::vars()",
    "std::env::vars_os()",
    "std::env::args_os()",
    "std::env::current_dir()",
    r#"std::env::set_current_dir("a")"#,
    "std::env::current_exe()",
    "std::env::temp_dir()",
    "std::env::home_dir()",
    "std::process::id()",
    "std::thread::current()",
    "std::thread::available_parallelism()",
    "std::io::stdin()",
];

#[test]
fn state_can_not_ask_the_machine() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("lints");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    let manifest = "[package]\nname = \"asks\"\nedition = \"2024\"\n[workspace]\n";
    fs::write(root.join("Cargo.toml"), manifest).unwrap();
    // One call per line, so a line number names it.
    let mut code: String = CALLS
        .iter()
        .enumerate()
        .map(|(at, call)| format!("pub fn f{at}() {{ let _ = {call}; }}\n"))
        .collect();
    code += "pub fn builder(_: std::thread::Builder) {}\n";
    fs::write(root.join("src/lib.rs"), &code).unwrap();

    let xtask = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = Command::new("cargo")
        .args(["clippy", "--offline", "--quiet", "--message-format=short"])
        .args(["--", "-Dclippy::disallowed_types"])
        .arg("-Dclippy::disallowed_methods")
        .current_dir(&root)
        .env("CLIPPY_CONF_DIR", xtask.join("../crates/sim"))
        .env("CARGO_TARGET_DIR", root.join("target"))
        // The gate measures the coverage of the tests with these.
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTC_WRAPPER")
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .output()
        .unwrap();
    let said = String::from_utf8(out.stderr).unwrap();
    for (at, line) in code.lines().enumerate() {
        let place = format!("lib.rs:{}:", at + 1);
        let refused = said
            .lines()
            .any(|l| l.contains(&place) && l.contains("disallowed"));
        assert!(refused, "Clippy allows `{line}`:\n{said}");
    }
    assert!(!said.contains("clippy.toml"), "{said}");
}
