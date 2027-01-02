//! The native player as a library: `kepler-player` runs it, and so does the player that `kepler
//! build` makes for a project, with the code of the project's blocks linked in (decision 0012). As
//! wasm, the binary holds the modules itself, see `main.rs`.

#![cfg(not(target_arch = "wasm32"))]

mod bench;
mod calm;
mod cli;
mod clock;
mod cues;
mod drive;
mod figure;
mod file;
mod hashes;
mod hud;
mod join;
mod keys;
mod live;
mod look;
pub mod marks;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the keys screen of the window (#325) shows it")
)]
mod menu;
mod orbit;
mod peers;
mod picture;
mod player;
mod presented;
mod project;
mod rig;
mod scene;
mod script;
mod settings;
mod show;
mod trace;
mod window;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

pub use project::Natives;

/// Runs the player with the arguments of the command line, as `kepler-player` does.
pub fn run() -> std::process::ExitCode {
    cli::run(None)
}

/// Runs the player of a project that `kepler build` made: each block's systems are native code,
/// linked into the program, and not cooked to wasm. Without a project folder on the command line,
/// it plays the folder `data`, relative to the program's folder: `project` beside it, or
/// `../Resources/project` in a macOS bundle.
pub fn run_native(natives: Natives, data: &str) -> std::process::ExitCode {
    cli::run(Some((natives, data)))
}
