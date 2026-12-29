use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::Result;

/// Works on the checkout around the current folder, wherever in it this runs.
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
    output_in(Path::new("."), program, args)
}

/// Runs a program in a folder and returns what it prints, without the last line break.
pub fn output_in(folder: &Path, program: &str, args: &[&str]) -> Result<String> {
    let bytes = bytes_in(folder, program, args)?;
    let text = String::from_utf8(bytes).map_err(|e| failed(program, args, &e.to_string()))?;
    Ok(text.trim_end().to_owned())
}

/// Runs a program in a folder and returns exactly what it prints.
pub fn bytes_in(folder: &Path, program: &str, args: &[&str]) -> Result<Vec<u8>> {
    let out = command(program, args)
        .current_dir(folder)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| failed(program, args, &e.to_string()))?;
    if !out.status.success() {
        return Err(failed(program, args, &String::from_utf8_lossy(&out.stderr)));
    }
    Ok(out.stdout)
}

pub fn read(path: impl AsRef<Path>) -> Result<String> {
    let path = path.as_ref();
    std::fs::read_to_string(path).map_err(|e| format!("can't read {}: {e}", path.display()))
}

/// Where cargo puts its builds.
pub fn target() -> Result<PathBuf> {
    let [target, _] = build_folders(Path::new("."))?;
    Ok(target)
}

/// Where cargo puts what it builds in a checkout: the results, and the files in between. That's
/// one folder, unless somebody sets `build.build-dir`.
pub fn build_folders(checkout: &Path) -> Result<[PathBuf; 2]> {
    let text = output_in(
        checkout,
        "cargo",
        &["metadata", "--no-deps", "--format-version", "1", "--locked"],
    )?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let folder = |name: &str| value[name].as_str().map(PathBuf::from);
    let target = folder("target_directory").ok_or("no target folder")?;
    let build = folder("build_directory").unwrap_or_else(|| target.clone());
    Ok([target, build])
}
