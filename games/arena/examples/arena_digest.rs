//! The playtests of UGAS, and one number for all of their states to compare platforms.
//! `tests/playtests.rs` runs them natively and prints the number. As wasm:
//!
//! ```bash
//! cargo test -p kepler-arena --test playtests digest -- --nocapture
//! cargo build -p kepler-arena --example arena_digest --target wasm32-unknown-unknown
//! node -e 'WebAssembly.instantiate(fs.readFileSync(process.argv[1])).then(({ instance }) =>
//!     console.log(BigInt.asUintN(64, instance.exports.arena_digest()).toString(16)))' \
//!     target/wasm32-unknown-unknown/debug/examples/arena_digest.wasm
//! ```

use kepler_arena::{Arena, DOCUMENTS, Input, Keys, ScriptClock, Setup};
use kepler_replay::Game;
use std::sync::Arc;

pub const MOVE_RIGHT: &str = include_str!("../playtests/move-right.json");
pub const CAST_FIREBALL: &str = include_str!("../playtests/cast-fireball.json");
pub const WALK_INTO_LAVA: &str = include_str!("../playtests/walk-into-lava.json");

pub enum Step {
    /// What the keys of this step changed.
    Inputs(Vec<Input>),
    Ticks(u64),
    Observe(String),
}

/// The steps of a playtest document, without its `expect`: the hub checks those.
pub fn steps(setup: &Setup, script: &str) -> Vec<Step> {
    let script: serde_json::Value = serde_json::from_str(script).unwrap();
    let mut keys = Keys::new(setup);
    let (mut clock, mut tick) = (ScriptClock::default(), 0);
    let steps = script["steps"].as_array().unwrap().iter();
    let steps = steps.filter(|step| step["expect"].is_null()).map(|step| {
        if let Some(set) = step["set"].as_object() {
            let inputs = set.iter();
            Step::Inputs(
                inputs
                    .flat_map(|(key, value)| keys.set(key, value.as_f64().unwrap() != 0.0))
                    .collect(),
            )
        } else if let Some(seconds) = step["advance"].as_f64() {
            let before = tick;
            tick = clock.advance(seconds).unwrap();
            Step::Ticks(tick - before)
        } else {
            Step::Observe(step["observe"].as_str().unwrap().to_owned())
        }
    });
    steps.collect()
}

/// Runs a playtest. `see` gets the game at each `observe`, with its label, and after each tick,
/// without one.
pub fn run(setup: &Arc<Setup>, script: &str, mut see: impl FnMut(Option<&str>, &Arena)) {
    let mut arena = Arena::new(setup, 7);
    for step in steps(setup, script) {
        match step {
            Step::Inputs(inputs) => inputs.iter().for_each(|i| arena.input(i).unwrap()),
            Step::Ticks(ticks) => {
                for _ in 0..ticks {
                    arena.tick().unwrap();
                    see(None, &arena);
                }
            }
            Step::Observe(label) => see(Some(&label), &arena),
        }
    }
}

/// FNV-1a over the state hash of each tick.
#[unsafe(no_mangle)]
pub extern "C" fn arena_digest() -> u64 {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let mut digest = 0xcbf2_9ce4_8422_2325u64;
    for script in [MOVE_RIGHT, CAST_FIREBALL, WALK_INTO_LAVA] {
        run(&setup, script, |_, arena| {
            for byte in arena.world().hash().unwrap().to_le_bytes() {
                digest = (digest ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        });
    }
    digest
}
