//! `kepler-player` plays a scene in a window, or without one. `--help` says how. As wasm it plays on
//! a web page, see `web.rs`.

#[cfg(not(target_arch = "wasm32"))]
mod cli;
mod clock;
mod orbit;
#[cfg(not(target_arch = "wasm32"))]
mod picture;
mod player;
mod scene;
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
