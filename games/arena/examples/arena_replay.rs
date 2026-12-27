//! Arena's replays as wasm, with documents that the module gets at run time: such as those that
//! agents just merged. A module without imports, like `arena_digest`. `apps/kepler/tests/demo.rs`
//! builds it and runs it in Node, to compare with `kepler play` and `kepler replay check`.
//!
//! The caller writes its input into buffers from [`alloc`]. The documents are a JSON object of file
//! names and texts. Each answer is JSON in a buffer of its own: its address in the high 32 bits of
//! the result, and its length in the low ones.

#[path = "arena_digest.rs"]
#[allow(dead_code)] // only its steps
mod arena_digest;

use arena_digest::{Step, steps};
use kepler_arena::{Arena, Input, Setup};
use kepler_replay::{Recorder, Replay, play};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// As `kepler play`, so that both write the same file.
const SEED: u64 = 7;
const EVERY: u64 = 600;

/// A buffer for the caller to fill. It is never freed: the module lives for one call or two.
#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: u32) -> *mut u8 {
    vec![0u8; len as usize].leak().as_mut_ptr()
}

/// Plays a replay again with these documents. Answers the ticks and the last state hash, or why
/// it isn't the same run.
///
/// # Safety
/// Each pointer comes from [`alloc`], with at most that length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn check(
    documents: *const u8,
    len: u32,
    replay: *const u8,
    size: u32,
) -> u64 {
    // SAFETY: as the caller promised.
    let (documents, replay) = unsafe { (bytes(documents, len), bytes(replay, size)) };
    answer(checked(documents, replay))
}

/// Plays a playtest with these documents and records it, as `kepler play --game arena` does.
/// Answers the replay as an array of bytes. A playtest's `expect` steps don't count here.
///
/// # Safety
/// Each pointer comes from [`alloc`], with at most that length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn record(
    documents: *const u8,
    len: u32,
    script: *const u8,
    size: u32,
) -> u64 {
    // SAFETY: as the caller promised.
    let (documents, script) = unsafe { (bytes(documents, len), bytes(script, size)) };
    answer(recorded(documents, script))
}

unsafe fn bytes<'a>(at: *const u8, len: u32) -> &'a [u8] {
    // SAFETY: the callers pass what they got.
    unsafe { std::slice::from_raw_parts(at, len as usize) }
}

fn answer(result: Result<Value, String>) -> u64 {
    let value = result.unwrap_or_else(|why| json!({ "error": why }));
    let text = value.to_string().into_bytes().leak();
    // wasm32 has 32-bit addresses.
    ((text.as_ptr() as u64) << 32) | text.len() as u64
}

fn setup(documents: &[u8]) -> Result<Arc<Setup>, String> {
    let texts: BTreeMap<String, String> =
        serde_json::from_slice(documents).map_err(|e| format!("the documents: {e}"))?;
    let texts: Vec<_> = texts
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    Setup::from_texts(&texts)
        .map(Arc::new)
        .map_err(|e| e.to_string())
}

fn checked(documents: &[u8], replay: &[u8]) -> Result<Value, String> {
    let setup = setup(documents)?;
    let replay = Replay::<Input>::from_bytes(replay).map_err(|e| e.to_string())?;
    let seed = replay.header.seed;
    replay
        .fits(&setup.header(seed))
        .map_err(|e| e.to_string())?;
    let fresh = || Arena::new(&setup, seed);
    play(&replay, fresh(), fresh).map_err(|e| e.to_string())?;
    let last = replay.hashes.last().ok_or("no hash")?;
    Ok(json!({ "ticks": replay.ticks(), "hash": format!("{last:016x}") }))
}

fn recorded(documents: &[u8], script: &[u8]) -> Result<Value, String> {
    let setup = setup(documents)?;
    let script = std::str::from_utf8(script).map_err(|e| e.to_string())?;
    let mut recorder = Recorder::new(Arena::new(&setup, SEED), setup.header(SEED), EVERY);
    for step in steps(&setup, script)? {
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
    Ok(json!(replay.to_bytes().map_err(|e| e.to_string())?))
}
