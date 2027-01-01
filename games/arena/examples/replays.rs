//! Arena's replays, natively, with the documents that this crate was built with. The web player's
//! gate, `apps/player/web/run.mjs check`, runs it: a replay that the wasm player wrote must play the
//! same here, and one recorded here must play the same as wasm.
//!
//! ```bash
//! cargo run -p kepler-arena --example replays -- check <replay>
//! cargo run -p kepler-arena --example replays -- record <playtest> <replay>
//! ```

#[path = "arena_digest.rs"]
#[allow(dead_code)] // only its steps
mod arena_digest;

use arena_digest::{Step, steps};
use kepler_arena::{Arena, DOCUMENTS, Input, Setup};
use kepler_replay::{Recorder, Replay, play};
use std::{fs, process::ExitCode, sync::Arc};

/// As `arena_replay`, so that both write the same file.
const SEED: u64 = 7;
const EVERY: u64 = 600;

const USAGE: &str = "usage: replays check <replay>
       replays record <playtest> <replay>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["check", replay] => check(replay),
        ["record", script, out] => record(script, out),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(said) => {
            println!("{said}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn setup() -> Result<Arc<Setup>, String> {
    Setup::from_texts(&DOCUMENTS)
        .map(Arc::new)
        .map_err(|e| e.to_string())
}

/// Says what the wasm player's `check` says, with the same state hash at the end.
fn check(path: &str) -> Result<String, String> {
    let setup = setup()?;
    let bytes = fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let replay = Replay::<Input>::from_bytes(&bytes).map_err(|e| format!("{path}: {e}"))?;
    let seed = replay.header.seed;
    replay
        .fits(&setup.header(seed))
        .map_err(|e| format!("{path}: {e}"))?;
    let fresh = || Arena::new(&setup, seed);
    play(&replay, fresh(), fresh).map_err(|e| format!("{path}: not the same run: {e}"))?;
    let hash = replay.hashes.last().ok_or("no hash")?;
    let (ticks, snapshots) = (replay.ticks(), replay.snapshots.len());
    Ok(format!(
        "{path}: the run is the same: {ticks} ticks, {snapshots} snapshots, state hash {hash:016x} at the end"
    ))
}

/// Plays a playtest and records it. Its `expect` steps don't count here.
fn record(script: &str, out: &str) -> Result<String, String> {
    let setup = setup()?;
    let text = fs::read_to_string(script).map_err(|e| format!("{script}: {e}"))?;
    let mut recorder = Recorder::new(Arena::new(&setup, SEED), setup.header(SEED), EVERY);
    for step in steps(&setup, &text)? {
        match step {
            Step::Inputs(inputs) => {
                for input in inputs {
                    recorder.input(input).map_err(|e| e.to_string())?;
                }
            }
            Step::Ticks(ticks) => recorder.advance(ticks).map_err(|e| e.to_string())?,
            Step::Observe(_) => {}
        }
    }
    let (replay, _) = recorder.finish().map_err(|e| e.to_string())?;
    let bytes = replay.to_bytes().map_err(|e| e.to_string())?;
    fs::write(out, bytes).map_err(|e| format!("{out}: {e}"))?;
    Ok(format!("recorded {} ticks in {out}", replay.ticks()))
}
