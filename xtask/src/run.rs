use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::Result;

/// Works on the checkout around the current folder, so that the train can run `main`'s copy of
/// this program on another checkout.
pub fn go_to_root() -> Result {
    let root = output("git", &["rev-parse", "--show-toplevel"])?;
    std::env::set_current_dir(&root).map_err(|e| format!("can't go to {root}: {e}"))
}

pub fn command(program: &str, args: &[&str]) -> Command {
    let mut command = Command::new(program);
    command.args(args);
    command
}

fn failed(program: &str, args: &[&str], why: &str) -> String {
    format!("failed: {program} {}\n{why}", args.join(" "))
}

/// Runs a program and shows what it prints.
pub fn show(program: &str, args: &[&str]) -> Result {
    show_command(&mut command(program, args))
}

pub fn show_command(command: &mut Command) -> Result {
    let text = format!("{command:?}").replace('"', "");
    println!("$ {text}");
    match command.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(_) => Err(format!("failed: {text}")),
        Err(e) => Err(format!("can't run {text}: {e}")),
    }
}

/// Runs a program and returns what it prints, without the last line break.
pub fn output(program: &str, args: &[&str]) -> Result<String> {
    let out = command(program, args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| failed(program, args, &e.to_string()))?;
    if !out.status.success() {
        return Err(failed(program, args, &String::from_utf8_lossy(&out.stderr)));
    }
    let text = String::from_utf8(out.stdout).map_err(|e| failed(program, args, &e.to_string()))?;
    Ok(text.trim_end().to_owned())
}

pub fn read(path: impl AsRef<Path>) -> Result<String> {
    let path = path.as_ref();
    std::fs::read_to_string(path).map_err(|e| format!("can't read {}: {e}", path.display()))
}

/// Where cargo puts its builds.
pub fn target() -> Result<PathBuf> {
    let text = output(
        "cargo",
        &["metadata", "--no-deps", "--format-version", "1", "--locked"],
    )?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let path = value["target_directory"].as_str();
    path.map(PathBuf::from)
        .ok_or_else(|| "no target folder".into())
}
