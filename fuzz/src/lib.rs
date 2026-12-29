//! What each fuzz target checks, for the bytes that libFuzzer gives it. A panic is a finding.
//!
//! Each decoder must refuse bad bytes with an error. What it accepts must come out the same way it
//! went in, and must not break what runs on it afterwards.

use std::{fs, path::Path, sync::OnceLock};

use kepler_content::Format;
use kepler_protocol::hub::{Call, FromHub};
use kepler_replay::{
    Game, Header, Recorder, Replay,
    ugas::{Input, Scene, Stage, Ugas},
};
use xxhash_rust::xxh3::xxh3_64;

/// Set by `cargo xtask fuzz` to a folder: the target writes its seeds there and stops.
const SEEDS: &str = "KEPLER_FUZZ_SEEDS";

const SEED: u64 = 7;

const SCENE: &str = r#"{
    "effects": [
        {"name": "GE_Burn", "duration": {"seconds": 3.0}, "period": {"seconds": 0.5},
         "modifiers": [{"attribute": "Health", "operation": "add", "value": -5.0}]},
        {"name": "GE_Haste", "duration": {"seconds": 2.0},
         "modifiers": [{"attribute": "Speed", "operation": "multiply", "value": 1.5}]}
    ],
    "controllers": [{"name": "GC_Hero", "attributes": [
        {"name": "Health", "base": 100.0}, {"name": "Speed", "base": 4.0}
    ]}],
    "entities": [
        {"name": "hero", "controller": "GC_Hero"},
        {"name": "goblin", "controller": "GC_Hero"}
    ]
}"#;

/// Requests as agents send them to the hub, and what it sends back.
const MESSAGES: &[&str] = &[
    r#"{"id": 1, "request": {"type": "open", "version": 10, "agent": "ada", "role": "author", "goal": "tune fire"}}"#,
    r#"{"id": 2, "session": "s", "request": {"type": "wait", "after": 0, "seconds": 1}}"#,
    r#"{"id": 3, "session": "s", "request": {"type": "read", "paths": ["e/burn.json#/period"], "workspace": null}}"#,
    r#"{"id": 4, "session": "s", "request": {"type": "claim", "what": ["effects/**"], "why": "tuning fire", "exclusive": false}}"#,
    r#"{"id": 5, "session": "s", "request": {"type": "edit", "workspace": null, "edit": {"base": 4, "reads": ["e/burn.json#/duration"], "why": "burn felt slow", "changes": [{"do": "set", "path": "e/burn.json#/period", "value": 0.5}], "links": []}}}"#,
    r#"{"id": 6, "session": "s", "request": {"type": "say", "to": {"role": "author"}, "thread": null, "text": "is fire weak?", "links": []}}"#,
    r#"{"id": 7, "session": "s", "request": {"type": "log", "after": 0, "limit": 20}}"#,
    r#"{"id": 8, "session": "s", "request": {"type": "drive", "game": "g", "character": "goblin-1"}}"#,
    r#"{"id": 9, "session": "s", "request": {"type": "act", "action": {"walk": [1.0, 0.0]}}}"#,
    r#"{"id": 10, "session": "s", "request": {"type": "close"}}"#,
    r#"{"id": 11, "session": "s", "request": {"type": "upload", "bytes": "a2VwbGVy"}}"#,
    r#"{"id": 12, "session": "s", "request": {"type": "upload", "bytes": "a2VwbGVyIQ=="}}"#,
    r#"{"type": "reply", "id": 1, "result": {"Err": {"code": "noSession", "message": "open first"}}, "inbox": []}"#,
];

fn stage() -> &'static Stage {
    static STAGE: OnceLock<Stage> = OnceLock::new();
    STAGE.get_or_init(|| {
        let scene: Scene = serde_json::from_str(SCENE).expect("the scene");
        Stage::new(&scene).expect("the stage")
    })
}

fn fresh() -> Ugas {
    stage().start(SEED).expect("the game")
}

/// A short run with effects, recorded with snapshots.
fn recorded() -> (Replay<Input>, Ugas) {
    let header = Header {
        build: kepler_replay::build(),
        content: 1,
        scripts: 0,
        seed: SEED,
    };
    let mut recorder = Recorder::new(fresh(), header, 20);
    let apply = |effect: &str, to: &str| Input::Apply {
        effect: effect.into(),
        to: to.into(),
        level: None,
    };
    recorder.input(apply("GE_Burn", "hero")).expect("an input");
    recorder.advance(25).expect("ticks");
    recorder
        .input(apply("GE_Haste", "goblin"))
        .expect("an input");
    recorder.advance(20).expect("ticks");
    recorder.finish().expect("the replay")
}

/// The fuzzer can't guess a checksum. An even first byte asks for a right one, so that it reaches
/// what comes after it: the rest is the body, behind the header of a real file. Real files start
/// with `K`, which is odd, so they stay as they are.
fn framed(data: &[u8], real: &[u8]) -> Vec<u8> {
    match data.split_first() {
        Some((first, body)) if first % 2 == 0 => {
            let mut bytes = real[..8].to_vec();
            bytes.extend(xxh3_64(body).to_le_bytes());
            bytes.extend(body);
            bytes
        }
        _ => data.to_vec(),
    }
}

/// A save is the 16 bytes of the header and then the body. `framed` gives them back.
fn unframed(bytes: &[u8]) -> Vec<u8> {
    let mut data = vec![0];
    data.extend(&bytes[16..]);
    data
}

fn saved_world() -> &'static [u8] {
    static SAVED: OnceLock<Vec<u8>> = OnceLock::new();
    SAVED.get_or_init(|| recorded().1.world().save().expect("a save"))
}

fn saved_replay() -> &'static [u8] {
    static SAVED: OnceLock<Vec<u8>> = OnceLock::new();
    SAVED.get_or_init(|| recorded().0.to_bytes().expect("a replay"))
}

/// Restores a world from a snapshot. It only takes the bytes that a save of that state writes, and
/// what it takes ticks without a panic and in bounded time.
pub fn snapshot(data: &[u8]) {
    let bytes = framed(data, saved_world());
    let mut game = fresh();
    if game.world_mut().load(&bytes).is_err() {
        return;
    }
    // Callers must ask this after a load: UGAS panics on an effect that the content lacks, and a
    // tick catches up on all that is due before its clock.
    if game.check().is_err() {
        return;
    }
    // A state with a NaN loads, but can't be saved, hashed or ticked.
    let Ok(again) = game.world().save() else {
        return;
    };
    assert!(again == bytes, "a save after the load writes other bytes");
    game.world()
        .hash()
        .expect("a world that saves can be hashed");
    // A tick may still fail, with a Base Value that isn't finite.
    for _ in 0..3 {
        let _ = game.tick();
    }
}

/// Reads a replay file. What it takes comes out the same, and plays without a panic.
pub fn replay(data: &[u8]) {
    let bytes = framed(data, saved_replay());
    let Ok(replay) = Replay::<Input>::from_bytes(&bytes) else {
        return;
    };
    let again = replay
        .to_bytes()
        .expect("a replay that was read can be written");
    let read = Replay::<Input>::from_bytes(&again).expect("a written replay can be read");
    assert!(read == replay, "a replay changes on its way through a file");
    // Bounded: a replay holds one hash per tick.
    let _ = kepler_replay::play(&replay, fresh(), fresh);
}

/// Reads a message of the hub's protocol, both ways. What it takes comes out the same.
pub fn protocol(data: &[u8]) {
    if let Ok(call) = serde_json::from_slice::<Call>(data) {
        let text = serde_json::to_vec(&call).expect("a call can be written");
        let again: Call = serde_json::from_slice(&text).expect("a written call can be read");
        assert!(again == call, "a call changes on its way through JSON");
    }
    if let Ok(message) = serde_json::from_slice::<FromHub>(data) {
        let text = serde_json::to_vec(&message).expect("a message can be written");
        let again: FromHub = serde_json::from_slice(&text).expect("a written message can be read");
        assert!(
            again == message,
            "a message changes on its way through JSON"
        );
    }
}

/// Checks a UGAS document, in YAML or in JSON, and loads a game from it.
pub fn ugas_document(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let format = match text.trim_start().starts_with(['{', '[']) {
        true => Format::Json,
        false => Format::Yaml,
    };
    let report = kepler_content::check("fuzz", text, format);
    let _ = kepler_content::load(vec![report]);
}

/// The seeds of a target that `cargo xtask fuzz` doesn't find in files. The UGAS documents come
/// from `gates/ugas/conformance`.
#[must_use]
pub fn seeds(target: &str) -> Vec<(String, Vec<u8>)> {
    match target {
        "snapshot" => {
            let mut game = fresh();
            let start = game.world().save().expect("a save");
            game.tick().expect("a tick");
            let tick = game.world().save().expect("a save");
            vec![
                ("start".into(), unframed(&start)),
                ("tick".into(), tick),
                ("end".into(), unframed(saved_world())),
                ("end-raw".into(), saved_world().to_vec()),
            ]
        }
        "replay" => {
            let bytes = saved_replay();
            vec![
                ("run".into(), unframed(bytes)),
                ("run-raw".into(), bytes.to_vec()),
            ]
        }
        "protocol" => MESSAGES
            .iter()
            .enumerate()
            .map(|(i, text)| (format!("message-{i}"), text.as_bytes().to_vec()))
            .collect(),
        _ => vec![],
    }
}

/// Writes the seeds and stops, when `cargo xtask fuzz` asks for them.
pub fn seeds_if_asked(target: &str) {
    let Some(folder) = std::env::var_os(SEEDS) else {
        return;
    };
    let folder = Path::new(&folder);
    fs::create_dir_all(folder).expect("the folder of the seeds");
    for (name, bytes) in seeds(target) {
        fs::write(folder.join(name), bytes).expect("a seed");
    }
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A seed that the decoder refuses starts the fuzzer nowhere.
    #[test]
    fn the_decoders_take_the_seeds() {
        for (name, bytes) in seeds("snapshot") {
            let mut game = fresh();
            game.world_mut()
                .load(&framed(&bytes, saved_world()))
                .expect(&name);
        }
        for (name, bytes) in seeds("replay") {
            Replay::<Input>::from_bytes(&framed(&bytes, saved_replay())).expect(&name);
        }
        for text in MESSAGES {
            let call = serde_json::from_str::<Call>(text).map(|_| ());
            let reply = serde_json::from_str::<FromHub>(text).map(|_| ());
            assert!(call.is_ok() || reply.is_ok(), "{text}: {call:?} {reply:?}");
        }
    }

    #[test]
    fn the_seeds_pass_the_checks() {
        for target in ["snapshot", "replay", "protocol"] {
            for (_, bytes) in seeds(target) {
                match target {
                    "snapshot" => snapshot(&bytes),
                    "replay" => replay(&bytes),
                    _ => protocol(&bytes),
                }
            }
        }
        ugas_document(b"kind: effect\nname: GE_Burn\n");
    }
}
