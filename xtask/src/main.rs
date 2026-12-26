use std::process::{Command, ExitCode};

const GATE: [&[&str]; 3] = [
    &["fmt", "--all", "--check"],
    &[
        "clippy",
        "--workspace",
        "--all-targets",
        "--locked",
        "--",
        "-D",
        "warnings",
    ],
    &["test", "--workspace", "--locked", "--quiet"],
];

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("gate") => gate(),
        _ => {
            eprintln!("usage: cargo xtask gate");
            ExitCode::FAILURE
        }
    }
}

fn gate() -> ExitCode {
    for args in GATE {
        println!("cargo {}", args.join(" "));
        let status = Command::new("cargo").args(args).status();
        if !status.is_ok_and(|s| s.success()) {
            eprintln!("failed: cargo {}", args.join(" "));
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
