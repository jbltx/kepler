//! The drift project of `crates/sim/runtime/tests/project` with the real runtime: UGAS, physics,
//! regions and the drift block's systems. The project comes in as bytes, as a browser has it, and
//! this writes down the state hash after each tick. Two engines that write the same text do the
//! same.
//!
//! The tests run it natively, with the block in wasmtime, and as wasm with the block in the
//! WebAssembly of a browser.

#[cfg(target_arch = "wasm32")]
mod wasm;

use std::{collections::BTreeMap, fmt::Write, path::Path};

use kepler_content::Memory;
use kepler_project::{Project, Step, SystemRef};
use kepler_replay::Game;
use kepler_runtime::{Actions, Runtime};
use kepler_script::{Script, Table};
use kepler_ugas::AttributeId;

/// The systems of the drift block that run after `Drift`, and for how many ticks. `Warm` is the
/// example of #943, `Shun` the one of #976, `Owner` the one of #1040, where player 0 takes the
/// role that controls `thing-1`, leaves it, and takes it again.
pub const RUNS: [(&str, u32); 3] = [("Warm", 40), ("Shun", 120), ("Owner", 40)];

/// The seats of the `Owner` run, by tick.
fn seat(system: &str, tick: u32) -> Option<Option<&'static str>> {
    match (system, tick) {
        ("Owner", 5 | 30) => Some(Some("pilot")),
        ("Owner", 20) => Some(None),
        _ => None,
    }
}

/// Where `Owner` writes who controls each entity.
const OWNER: &str = "drift_owner";

/// The seed of each run, as in the runtime's own tests.
const SEED: u64 = 7;

/// Files as one run of bytes: for each, the length of its path, the path, the length of its bytes
/// and the bytes. Lengths are 4 bytes, little-endian.
#[must_use]
pub fn pack(files: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let mut bytes = vec![];
    for (path, content) in files {
        for part in [path.as_bytes(), content] {
            let length = u32::try_from(part.len()).expect("under 4 GiB");
            bytes.extend(length.to_le_bytes());
            bytes.extend(part);
        }
    }
    bytes
}

/// The files of [`pack`].
///
/// # Panics
/// If `bytes` aren't what [`pack`] gives.
#[must_use]
pub fn unpack(mut bytes: &[u8]) -> Memory {
    fn part(bytes: &mut &[u8]) -> Vec<u8> {
        let (length, rest) = bytes.split_at(4);
        let length = u32::from_le_bytes(length.try_into().unwrap()) as usize;
        let (part, rest) = rest.split_at(length);
        *bytes = rest;
        part.to_vec()
    }
    let mut files = BTreeMap::new();
    while !bytes.is_empty() {
        let path = String::from_utf8(part(&mut bytes)).expect("a path is text");
        files.insert(path, part(&mut bytes));
    }
    Memory::new(files).unwrap()
}

/// The project with `system` of the drift block after `Drift`.
fn with(files: &Memory, system: &str) -> Project {
    let mut project = kepler_project::load_in(files, Path::new(""))
        .unwrap_or_else(|problems| panic!("{problems:#?}"));
    project.blocks[0].systems.push(system.into());
    project.tick.push(SystemRef {
        block: "drift".into(),
        system: system.into(),
    });
    project.order.push(Step::System(1));
    project
}

fn push(player: u32, name: &str, value: f64) -> Actions {
    Actions {
        player,
        values: BTreeMap::from([(name.to_string(), value)]),
    }
}

/// Runs each of [`RUNS`] with a script of the drift block from `script`, with the players' pushes
/// and pulls of the runtime's own tests. A line for the state hash after each tick, then the `Speed`
/// of each thing, and who controls it where `Owner` says. Each line starts with the name of the system, and a failure says so on it.
///
/// # Panics
/// If the project doesn't load or start.
pub fn play(files: &Memory, mut script: impl FnMut() -> Script) -> String {
    let mut log = String::new();
    for (system, ticks) in RUNS {
        let scripts = BTreeMap::from([("drift".to_string(), (script(), 1))]);
        let mut runtime = Runtime::new(&with(files, system), scripts, SEED).unwrap();
        for tick in 0..ticks {
            if let Some(role) = seat(system, tick) {
                assert!(runtime.seat(0, role));
            }
            if tick % 7 == 3 {
                runtime.input(&push(0, "Push", 0.5)).unwrap();
            }
            if tick % 11 == 5 {
                runtime.input(&push(1, "Pull", 0.25)).unwrap();
            }
            if let Err(error) = runtime.tick() {
                writeln!(log, "{system} tick {tick}: {error}").unwrap();
            }
            for failure in runtime.take_failures() {
                writeln!(log, "{system} tick {tick}: {failure}").unwrap();
            }
            let hash = runtime.world().hash().unwrap();
            writeln!(log, "{system} tick {tick}: {hash:016x}").unwrap();
        }
        for thing in ["thing-1", "thing-2"] {
            let entity = runtime.entity(thing).unwrap();
            let view = kepler_ugas::view(runtime.world(), entity).unwrap();
            let speed = view.current(AttributeId::of("Speed"));
            writeln!(log, "{system} {thing}: Speed {speed:?}").unwrap();
            if runtime.world().has_part::<Table>(OWNER) {
                let owner = runtime
                    .world()
                    .part::<Table>(OWNER)
                    .get(entity)
                    .map(<[f64]>::to_vec);
                writeln!(log, "{system} {thing}: owner {owner:?}").unwrap();
            }
        }
    }
    log
}
