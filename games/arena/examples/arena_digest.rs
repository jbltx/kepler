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

pub const MOVE_RIGHT: &str = include_str!("../legacy/playtests/move-right.json");
pub const CAST_FIREBALL: &str = include_str!("../legacy/playtests/cast-fireball.json");
pub const WALK_INTO_LAVA: &str = include_str!("../legacy/playtests/walk-into-lava.json");
pub const FIREBALL_DOWNS_GOBLIN: &str =
    include_str!("../legacy/playtests/rounds-goblin-goes-down.json");
pub const HERO_RESPAWNS: &str = include_str!("../legacy/playtests/rounds-hero-respawns.json");
pub const ROUND_WON: &str = include_str!("../legacy/playtests/rounds-won.json");
pub const ROUND_LOST: &str = include_str!("../legacy/playtests/rounds-lost.json");
pub const GOBLIN_SEES_YOU: &str = include_str!("../legacy/playtests/goblin-sees-you.json");
pub const GOBLIN_HITS_YOU: &str = include_str!("../legacy/playtests/goblin-hits-you.json");
/// All of them, in the order of the digest.
pub const PLAYTESTS: [&str; 9] = [
    MOVE_RIGHT,
    CAST_FIREBALL,
    WALK_INTO_LAVA,
    FIREBALL_DOWNS_GOBLIN,
    HERO_RESPAWNS,
    ROUND_WON,
    ROUND_LOST,
    GOBLIN_SEES_YOU,
    GOBLIN_HITS_YOU,
];

pub enum Step {
    /// What the keys of this step changed.
    Inputs(Vec<Input>),
    Ticks(u64),
    Observe(String),
}

/// The steps of a playtest document, without its `expect`: the hub checks those.
///
/// # Errors
/// If the document isn't a playtest. A caller of `arena_replay` can pass any text.
pub fn steps(setup: &Setup, script: &str) -> Result<Vec<Step>, String> {
    let script: serde_json::Value =
        serde_json::from_str(script).map_err(|e| format!("the script: {e}"))?;
    let steps = script["steps"]
        .as_array()
        .ok_or("the script has no array of steps")?;
    let mut keys = Keys::new(setup);
    let (mut clock, mut tick) = (ScriptClock::default(), 0);
    let steps = steps.iter().filter(|step| step["expect"].is_null());
    steps
        .map(|step| {
            if let Some(set) = step["set"].as_object() {
                let mut inputs = vec![];
                for (key, value) in set {
                    let value = value
                        .as_f64()
                        .ok_or_else(|| format!("{key} is set to {value}, not a number"))?;
                    inputs.extend(keys.set(key, value != 0.0));
                }
                Ok(Step::Inputs(inputs))
            } else if let Some(seconds) = step["advance"].as_f64() {
                let before = tick;
                tick = clock
                    .advance(seconds)
                    .ok_or_else(|| format!("can't advance {seconds} seconds"))?;
                Ok(Step::Ticks(tick - before))
            } else if let Some(label) = step["observe"].as_str() {
                Ok(Step::Observe(label.to_owned()))
            } else {
                Err(format!(
                    "a step that sets, advances or observes nothing: {step}"
                ))
            }
        })
        .collect()
}

/// Runs a playtest. `see` gets the game at each `observe`, with its label, and after each tick,
/// without one.
pub fn run(setup: &Arc<Setup>, script: &str, mut see: impl FnMut(Option<&str>, &Arena)) {
    let mut arena = Arena::new(setup, 7);
    for step in steps(setup, script).expect("a playtest") {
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
    for script in PLAYTESTS {
        run(&setup, script, |_, arena| {
            for byte in arena.world().hash().unwrap().to_le_bytes() {
                digest = (digest ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        });
    }
    digest
}
