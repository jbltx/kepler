//! The player on a web page, without a browser: nothing here needs a GPU.

use crate::{
    Result,
    run::{command, show_command},
    tools::wasi_sdk,
};

fn with_wasi_sdk(program: &str, args: &[&str]) -> Result {
    let mut command = command(program, args);
    command.env("WASI_SDK_PATH", wasi_sdk()?);
    show_command(&mut command)
}

/// The code that only a browser runs. The other lints never see it.
pub fn lints() -> Result {
    let args = "clippy -p kepler-player -p kepler-script --features kepler-script/wasm \
                --target wasm32-unknown-unknown --locked -- -D warnings";
    with_wasi_sdk("cargo", &args.split_whitespace().collect::<Vec<_>>())
}

/// The project that the page plays here, and the keys that play it.
const PROJECT: &str = "games/playground";
const KEYS: &str = "games/playground/tests/keys.json";

/// Builds the page. Then it plays a project and a pile of bodies as wasm, and compares them with the
/// native player.
pub fn check() -> Result {
    with_wasi_sdk("node", &["apps/player/web/run.mjs", "check", PROJECT, KEYS])
}
