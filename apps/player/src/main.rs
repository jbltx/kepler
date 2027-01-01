//! `kepler-player` plays arena in a window, or without one. `--help` says how. As wasm it plays on a
//! web page, see `web.rs`.

mod arena;
mod bench;
mod bubbles;
mod calm;
#[cfg(not(target_arch = "wasm32"))]
mod cli;
mod clock;
#[cfg(not(target_arch = "wasm32"))]
mod drive;
mod figure;
#[cfg(not(target_arch = "wasm32"))]
mod file;
mod follow;
mod hashes;
mod hud;
mod join;
mod keys;
mod live;
mod look;
#[cfg(not(target_arch = "wasm32"))]
mod marks;
#[cfg(not(target_arch = "wasm32"))]
mod menu;
mod orbit;
#[cfg(not(target_arch = "wasm32"))]
mod picture;
mod player;
#[cfg(not(target_arch = "wasm32"))]
mod presented;
#[cfg(not(target_arch = "wasm32"))]
mod project;
mod remap;
#[cfg(not(target_arch = "wasm32"))]
mod rig;
mod scene;
#[cfg(not(target_arch = "wasm32"))]
mod script;
mod settings;
mod show;
mod trace;
#[cfg(target_arch = "wasm32")]
mod web;
mod window;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    cli::run()
}

/// The page calls the functions in `web.rs` instead.
#[cfg(target_arch = "wasm32")]
fn main() {}
