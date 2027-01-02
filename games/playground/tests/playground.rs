//! The playground runs through `kepler-runtime` with no window and no sound card: each playtest in
//! `playtests/` plays, and the balls go where it says. Its block gives the same state cooked to wasm
//! as native.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use kepler_cook::{Cook, Store};
use kepler_physics::Physics;
use kepler_project::Project;
use kepler_protocol::InputValue;
use kepler_protocol::playtest::{Script as Playtest, Step};
use kepler_replay::Game;
use kepler_runtime::{Actions, Runtime};
use kepler_script::{Engine, Script};

const SEED: u64 = 3;
const BALLS: [&str; 4] = ["driven", "seeker-1", "seeker-2", "seeker-3"];

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn loaded() -> Project {
    kepler_project::load(&folder()).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

fn native(project: &Project) -> Runtime {
    let script = Script::native(kepler_block_seek::SCRIPT).unwrap();
    let scripts = BTreeMap::from([("seek".to_string(), (script, 1))]);
    seated(Runtime::new(project, scripts, SEED).unwrap())
}

/// Seats the player of a playtest as `kepler play` does: in the first role with a seat.
fn seated(mut runtime: Runtime) -> Runtime {
    assert!(runtime.seat(0, Some("driver")));
    runtime
}

/// What a playtest sees at a label.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    /// Where each ball is, in the order of [`BALLS`].
    at: Vec<[f64; 3]>,
    caught: f64,
    hash: u64,
}

fn seen(runtime: &Runtime) -> Seen {
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    let at = BALLS
        .iter()
        .map(|ball| {
            let entity = runtime.entity(ball).unwrap();
            let p = physics.transform(entity).unwrap().position;
            [p.x, p.y, p.z].map(f64::from)
        })
        .collect();
    let caught = runtime
        .values("seek_caught")
        .and_then(|v| v.first().copied())
        .unwrap_or(0.0);
    let hash = runtime.world().hash().unwrap();
    Seen { at, caught, hash }
}

/// Plays a playtest as `kepler play` does: a value that a step sets holds until another step sets
/// it, and `advance` runs `round(seconds * 60)` ticks. Gives what each `observe` saw.
fn play(runtime: &mut Runtime, name: &str) -> BTreeMap<String, Seen> {
    let text = fs::read_to_string(folder().join("playtests").join(name)).unwrap();
    let playtest: Playtest = serde_json::from_str(&text).unwrap();
    let mut held: BTreeMap<u32, BTreeMap<String, f64>> = BTreeMap::new();
    let mut labels = BTreeMap::new();
    for step in playtest.steps() {
        match step {
            Step::Set(set) => {
                let values = held.entry(set.player).or_default();
                for (action, value) in &set.set {
                    let InputValue::One(value) = value else {
                        panic!("{} takes one number", action.as_str());
                    };
                    values.insert(action.as_str().to_owned(), *value);
                }
            }
            Step::Advance(advance) => {
                let ticks = (advance.advance.get() * 60.0).round() as u64;
                for _ in 0..ticks {
                    for (player, values) in &held {
                        let actions = Actions {
                            player: *player,
                            values: values.clone(),
                        };
                        runtime.input(&actions).unwrap();
                    }
                    runtime.tick().unwrap();
                }
                assert_eq!(runtime.take_failures(), Vec::<String>::new());
            }
            Step::Observe(observe) => {
                labels.insert(observe.observe.as_str().to_owned(), seen(runtime));
            }
            other => panic!("a project's playtest only sets, advances and observes: {other:?}"),
        }
    }
    labels
}

fn near(got: f64, want: f64, by: f64) -> bool {
    (got - want).abs() <= by
}

fn flat_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (dx, dz) = (a[0] - b[0], a[2] - b[2]);
    (dx * dx + dz * dz).sqrt()
}

#[test]
fn the_project_loads_with_its_block_and_its_look() {
    let project = loaded();
    assert_eq!(project.name, "playground");
    assert_eq!(project.blocks.len(), 1);
    assert_eq!(project.blocks[0].systems, ["Drive", "Seek"]);
    assert_eq!(project.figures.len(), 2);
    assert_eq!(project.cameras.len(), 1);
    assert_eq!(project.cameras[0].follow.as_deref(), Some("driven"));
    // It stays level while the ball rolls.
    assert_eq!(project.cameras[0].turns, kepler_project::Turns::Heading);
}

#[test]
fn the_player_drives_the_ball_with_the_input_actions() {
    let project = loaded();
    let seen = play(&mut native(&project), "drive.json");
    let [start, right, back, stopped, diagonal] = [
        "start",
        "went-right",
        "went-back",
        "stopped",
        "went-diagonally",
    ]
    .map(|label| seen[label].at[0]);
    assert_eq!(start, [0.0, 0.5, 0.0]);
    // Four metres a second, less the tick before the first velocity counts.
    assert!(near(right[0], 4.0, 0.2), "{right:?}");
    assert!(near(right[2], 0.0, 0.05), "{right:?}");
    assert!(near(back[0], right[0], 0.2), "{back:?}");
    assert!(near(back[2], -4.0, 0.2), "{back:?}");
    // With no input it stops, on the ground.
    assert!(flat_distance(stopped, back) < 0.2, "{stopped:?}");
    assert!(near(stopped[1], 0.5, 0.05), "{stopped:?}");
    // Both axes at once go four metres a second too, not 5.7.
    assert!(
        near(flat_distance(diagonal, stopped), 4.0, 0.2),
        "{stopped:?} to {diagonal:?}"
    );
    assert!(
        near(diagonal[0] - stopped[0], diagonal[2] - stopped[2], 0.05),
        "{diagonal:?}"
    );
}

#[test]
fn the_seekers_roll_toward_the_ball_and_the_counter_counts_each_one_that_reaches_it() {
    let project = loaded();
    let seen = play(&mut native(&project), "seekers-reach.json");
    let (start, rolling, reached) = (&seen["start"], &seen["rolling"], &seen["reached"]);
    assert_eq!(start.caught, 0.0);
    let driven = start.at[0];
    for ball in 1..4 {
        let before = flat_distance(start.at[ball], driven);
        let after = flat_distance(rolling.at[ball], rolling.at[0]);
        // Two metres a second.
        assert!(
            near(before - after, 2.0, 0.2),
            "ball {ball}: {before} to {after}"
        );
    }
    assert_eq!(rolling.caught, 0.0);
    // Seekers 1 and 2 start 8 and 10 m away and reach it within 5 s, seeker 3 at 12 m doesn't.
    // Each goes back 10 m and comes again.
    assert_eq!(reached.caught, 2.0, "{reached:?}");
    assert!(
        flat_distance(reached.at[3], reached.at[0]) < 3.0,
        "{reached:?}"
    );
}

#[test]
fn the_same_playtest_gives_the_same_bits() {
    let project = loaded();
    let first = play(&mut native(&project), "seekers-reach.json");
    let second = play(&mut native(&project), "seekers-reach.json");
    assert_eq!(first, second);
}

/// The HUD names the block's resource by its own name, as the runtime gives it, so the counter
/// it shows is the one the seekers count.
#[test]
fn the_hud_shows_the_counter_of_the_runtime() {
    let text = fs::read_to_string(folder().join("ui/hud.json")).unwrap();
    let names = kepler_ui::Names {
        numbers: &["seek_caught"],
        flags: &[],
        texts: &[],
    };
    let screen = kepler_ui::Screen::read("ui/hud.json", &text, &names)
        .unwrap_or_else(|problems| panic!("{problems:?}"));
    let project = loaded();
    let mut runtime = native(&project);
    play(&mut runtime, "seekers-reach.json");
    let caught = runtime
        .values("seek_caught")
        .expect("the block writes seek_caught");
    let mut values = kepler_ui::Values::default();
    values.set_number("seek_caught", caught[0]);
    assert_eq!(texts(&screen.show(&values).unwrap()), ["Caught 2"]);
}

/// The texts of a shown screen, in order.
fn texts(shown: &kepler_ui::Shown) -> Vec<String> {
    match &shown.content {
        kepler_ui::ShownContent::Boxes { children, .. } => {
            children.iter().flat_map(texts).collect()
        }
        kepler_ui::ShownContent::Text { text, .. } => vec![text.clone()],
        kepler_ui::ShownContent::Bar { .. } => vec![],
    }
}

/// The block's crate, cooked as `kepler play` cooks it, runs in the wasm sandbox with the bits of
/// native code.
#[test]
fn the_cooked_block_plays_with_the_bits_of_native_code() {
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("playground");
    let cook = Cook::new(out.join("build"), Store::new(out.join("store")));
    let manifest = folder().join("blocks/seek/systems/seek/Cargo.toml");
    let cooked = cook.cook(&manifest).unwrap();
    assert_eq!(cooked.names, ["Drive", "Seek"]);
    let code = cook.store().get(cooked.hash).unwrap().unwrap();
    let project = loaded();
    let wasm = || {
        let script = Script::wasm(&Engine::new(), &code).unwrap();
        let scripts = BTreeMap::from([("seek".to_string(), (script, 1))]);
        seated(Runtime::new(&project, scripts, SEED).unwrap())
    };
    for playtest in ["drive.json", "seekers-reach.json"] {
        let got = play(&mut wasm(), playtest);
        assert_eq!(got, play(&mut native(&project), playtest), "{playtest}");
    }
}

/// The texts of a screen document, at any depth.
fn written(value: &serde_json::Value, out: &mut String) {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(serde_json::Value::String(text)) = map.get("text") {
                out.push_str(text);
            }
            map.values().for_each(|v| written(v, out));
        }
        serde_json::Value::Array(list) => list.iter().for_each(|v| written(v, out)),
        _ => {}
    }
}

/// Of each game beside this one too.
#[test]
fn the_font_has_every_character_of_the_screens() {
    let mut screens = 0;
    for game in fs::read_dir(folder().join("..")).unwrap() {
        let Ok(files) = fs::read_dir(game.unwrap().path().join("ui")) else {
            continue;
        };
        for file in files {
            let path = file.unwrap().path();
            let document = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
            let mut text = String::new();
            written(&document, &mut text);
            assert_eq!(kepler_ui::not_in_font(&text), "", "{}", path.display());
            screens += 1;
        }
    }
    assert!(screens >= 2, "{screens} screens");
}
