//! Arena as a project: `project.toml` and its blocks, run by `kepler-runtime` with no code of
//! arena's own. Each playtest of `playtests/` plays and gives what it expects, and the blocks
//! cooked to wasm give the bits of native code.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use kepler_cook::{Cook, Store};
use kepler_physics::Physics;
use kepler_project::Project;
use kepler_protocol::InputValue;
use kepler_protocol::playtest::{Expect, Script as Playtest, Step};
use kepler_replay::Game;
use kepler_runtime::{Actions, Runtime};
use kepler_script::{Engine, Script, Table};
use kepler_ugas::{AttributeId, EffectId, EffectSpec, TagId, apply_from_world};

const SEED: u64 = 7;

/// The systems of each block that has some.
const BLOCKS: [(&str, kepler_sdk::Script); 6] = [
    ("chase", kepler_arena_block_chase::SCRIPT),
    ("minds", kepler_arena_block_minds::SCRIPT),
    ("perception", kepler_arena_block_perception::SCRIPT),
    ("reach", kepler_arena_block_reach::SCRIPT),
    ("rounds", kepler_arena_block_rounds::SCRIPT),
    ("walk", kepler_arena_block_walk::SCRIPT),
];

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn loaded() -> Project {
    kepler_project::load(&folder()).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

fn native() -> Runtime {
    seated(run(&loaded()))
}

/// `project` with the blocks' native code, and nobody seated.
fn run(project: &Project) -> Runtime {
    let scripts = BLOCKS.map(|(block, script)| {
        let script = Script::native(script).unwrap();
        (block.to_owned(), (script, 1))
    });
    Runtime::new(project, BTreeMap::from(scripts), SEED).unwrap()
}

/// Arena with more components on `player-1`.
fn with_hero(components: &[(&str, &[f64])]) -> Project {
    let mut project = loaded();
    let hero = project
        .starts
        .iter_mut()
        .find(|s| s.placement == "player-1");
    let hero = hero.unwrap();
    for (name, value) in components {
        hero.components.insert((*name).to_owned(), value.to_vec());
    }
    project
}

/// Seats the player of a playtest as a server seats the first who joins.
fn seated(mut runtime: Runtime) -> Runtime {
    assert!(runtime.seat(0, Some("hero")));
    runtime
}

/// What a playtest gave.
#[derive(Debug, Default, PartialEq)]
struct Played {
    /// The state hash at each label.
    hashes: BTreeMap<String, u64>,
    /// What an `expect` wanted and didn't get, after the label it stands under.
    unmet: Vec<(String, String)>,
}

/// Plays a playtest: a value that a step sets holds until another step sets it, as a key that
/// stays down, and `advance` runs `round(seconds * 60)` ticks.
fn play(runtime: &mut Runtime, name: &str) -> Played {
    let text = fs::read_to_string(folder().join("playtests").join(name)).unwrap();
    let playtest: Playtest = serde_json::from_str(&text).unwrap();
    let mut held: BTreeMap<u32, BTreeMap<String, f64>> = BTreeMap::new();
    let mut played = Played::default();
    let mut label = String::new();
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
                assert_eq!(runtime.take_failures(), Vec::<String>::new(), "{name}");
            }
            Step::Observe(observe) => {
                label = observe.observe.as_str().to_owned();
                let hash = runtime.world().hash().unwrap();
                played.hashes.insert(label.clone(), hash);
            }
            Step::Expect(expect) => {
                let unmet = unmet(runtime, expect);
                played
                    .unmet
                    .extend(unmet.into_iter().map(|why| (label.clone(), why)));
            }
            other => panic!("{name}: no step for a project: {other:?}"),
        }
    }
    played
}

/// What the instance of an `expect` has otherwise.
fn unmet(runtime: &Runtime, expect: &Expect) -> Vec<String> {
    let name = expect.expect.as_str();
    let entity = runtime.entity(name).unwrap();
    let view = kepler_ugas::view(runtime.world(), entity).unwrap();
    let mut unmet = vec![];
    for (attribute, want) in &expect.attributes {
        let got = view.current(AttributeId::of(attribute.as_str()));
        if got != Some(want.get()) {
            let attribute = attribute.as_str();
            unmet.push(format!(
                "{name} has {attribute} {got:?}, not {}",
                want.get()
            ));
        }
    }
    let wanted = expect.tags.iter().map(|tag| (tag, true));
    for (tag, want) in wanted.chain(expect.without.iter().map(|tag| (tag, false))) {
        if (view.all_tag_count(TagId::of(tag.as_str())) > 0) != want {
            unmet.push(format!("{name} with {}: {}", tag.as_str(), !want));
        }
    }
    unmet
}

fn place(runtime: &Runtime, name: &str) -> [f32; 3] {
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    let p = physics
        .transform(runtime.entity(name).unwrap())
        .unwrap()
        .position;
    [p.x, p.y, p.z]
}

fn playtests() -> Vec<String> {
    let mut files: Vec<String> = fs::read_dir(folder().join("playtests"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort_unstable();
    assert_eq!(files.len(), 9);
    files
}

#[test]
fn a_playtest_gives_what_it_expects() {
    let mut wrong = vec![];
    for file in playtests() {
        let played = play(&mut native(), &file);
        if !played.unmet.is_empty() {
            wrong.push(format!("{file}: {:#?}", played.unmet));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_hero_walks_at_its_speed() {
    let mut runtime = native();
    play(&mut runtime, "move-right.json");
    let [x, y, z] = place(&runtime, "player-1");
    assert!((x - 5.0).abs() < 0.2, "{x}");
    assert!((y - 0.4).abs() < 0.05, "{y}");
    assert!(z.abs() < 0.05, "{z}");
}

/// Nobody writes who walks the hero: the player who holds its role does, and nobody once they leave
/// it. A goblin that a player controls has no walk speed, so the walk leaves it alone.
#[test]
fn the_walk_follows_the_seat_of_the_hero() {
    let mut runtime = native();
    assert!(runtime.seat(1, Some("goblin-mind")));
    assert!(runtime.seat(0, None));
    let goblin = runtime.entity("goblin-1").unwrap();
    assert_eq!(runtime.player_of(goblin), Some(1));
    play(&mut runtime, "move-right.json");
    let [x, _, z] = place(&runtime, "player-1");
    assert!(x.abs() < 0.05 && z.abs() < 0.05, "{x}, {z}");
}

/// The options of arena's copy of the walk block that arena doesn't use: a player who walks the
/// hero without its seat, and another way ahead. A driver that is no player walks nobody.
#[test]
fn a_walk_driver_and_a_facing_replace_the_seat_and_the_way_ahead() {
    let back: &[f64] = &[0.0, 2.0];
    for (driver, facing, want) in [
        (0.0, [0.0, 0.0], 5.0),
        (0.0, [0.0, 2.0], -5.0),
        (0.5, [0.0, 2.0], 0.0),
    ] {
        let project = with_hero(&[("walk_driver", &[driver]), ("walk_facing", &facing)]);
        let mut runtime = run(&project);
        play(&mut runtime, "move-right.json");
        let [x, _, _] = place(&runtime, "player-1");
        assert!(
            (f64::from(x) - want).abs() < 0.2,
            "{driver} {facing:?}: {x}"
        );
    }
    // The seat's player still walks it if the project says only the way ahead.
    let mut runtime = seated(run(&with_hero(&[("walk_facing", back)])));
    play(&mut runtime, "move-right.json");
    let [x, _, _] = place(&runtime, "player-1");
    assert!((x + 5.0).abs() < 0.2, "{x}");
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Changes one place of a file.
fn edit(file: &Path, from: &str, to: &str) {
    let text = fs::read_to_string(file).unwrap();
    assert_eq!(text.matches(from).count(), 1, "{from}");
    fs::write(file, text.replace(from, to)).unwrap();
}

/// A copy of arena that plays a match, as the rounds block's KB says: with the document that arena
/// left out, its set on the hero, and `Match` after `Rounds`.
fn with_match(test: &str) -> Project {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = fs::remove_dir_all(&root);
    copy(&folder(), &root);
    let document = "rounds/entities/rounds_match.yaml";
    fs::copy(
        folder().join("../../blocks").join(document),
        root.join("blocks").join(document),
    )
    .unwrap();
    edit(
        &root.join("entities/controllers.yaml"),
        "  - name: SpellcastingSet\n",
        "  - name: SpellcastingSet\n  - name: RoundsMatchAttributeSet\n",
    );
    let project = root.join("project.toml");
    edit(
        &project,
        "    \"rounds/Rounds\",\n",
        "    \"rounds/Rounds\",\n    \"rounds/Match\",\n",
    );
    edit(
        &project,
        "systems = [\"Rounds\"]",
        "systems = [\"Rounds\", \"Match\"]",
    );
    edit(
        &project,
        "rounds_lives = [2]",
        "rounds_lives = [2], rounds_match = [2], rounds_pause = [30]",
    );
    kepler_project::load(&root).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

/// Claws each of `who` down to 0 Health, and runs a tick.
fn fall(runtime: &mut Runtime, who: &[&str]) {
    for who in who {
        let who = runtime.entity(who).unwrap();
        let is_up = |runtime: &Runtime| {
            let view = kepler_ugas::view(runtime.world(), who).unwrap();
            view.current(AttributeId::of("Health")) > Some(0.0)
        };
        while is_up(runtime) {
            let claw = EffectSpec::new(EffectId::of("ReachEffect"));
            apply_from_world(runtime.world_mut(), who, claw).unwrap();
        }
    }
    runtime.tick().unwrap();
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
}

/// The last of both teams fall in one tick: nobody wins, and the match counts a lost round for
/// both. A goblin that lost its team is in no round, so it neither holds it open nor loses it.
#[test]
fn a_draw_counts_for_nobody_and_a_unit_without_a_team_takes_no_part() {
    let mut runtime = seated(run(&with_match("arena-draw")));
    let hero = runtime.entity("player-1").unwrap();
    let goblin = runtime.entity("goblin-1").unwrap();
    for (component, who, value) in [
        ("rounds_lives", hero, vec![1.0]),
        ("rounds_team", goblin, vec![]),
    ] {
        let mut table = runtime.world_mut().part_mut::<Table>(component);
        table.insert(who, value);
    }
    fall(&mut runtime, &["player-1", "goblin-2"]);
    assert_eq!(runtime.values("rounds_outcome").unwrap(), [0.0]);
    let score = runtime.values("rounds_score").unwrap();
    assert_eq!(score, [1.0, 0.0, 2.0, 0.0]);
    let view = kepler_ugas::view(runtime.world(), hero).unwrap();
    assert_eq!(view.current(AttributeId::of("RoundsLost")), Some(1.0));
    for (who, lost) in [("player-1", 1), ("goblin-2", 1), ("goblin-1", 0)] {
        let entity = runtime.entity(who).unwrap();
        let view = kepler_ugas::view(runtime.world(), entity).unwrap();
        assert_eq!(view.all_tag_count(TagId::of("Round.Lost")), lost, "{who}");
    }
}

/// Arena leaves the block's match out, and can take it in. Then a round that the hero wins counts,
/// the next one starts after the pause, and two won rounds end the match.
#[test]
fn arena_can_take_in_the_match_of_its_rounds() {
    let project = with_match("arena-match");
    let mut runtime = seated(run(&project));
    let win = |runtime: &mut Runtime| fall(runtime, &["goblin-1", "goblin-2"]);
    win(&mut runtime);
    let score = |runtime: &Runtime| runtime.values("rounds_score").unwrap();
    assert_eq!(score(&runtime), [1.0, 1.0, 2.0, 0.0]);
    for _ in 0..30 {
        runtime.tick().unwrap();
    }
    assert_eq!(runtime.values("rounds_clock").unwrap()[0], 2.0);
    win(&mut runtime);
    assert_eq!(score(&runtime), [1.0, 2.0, 2.0, 0.0]);
    let hero = runtime.entity("player-1").unwrap();
    let view = kepler_ugas::view(runtime.world(), hero).unwrap();
    assert_eq!(view.current(AttributeId::of("RoundsWon")), Some(2.0));
    assert_eq!(view.all_tag_count(TagId::of("Match.Won")), 1);
    drop(view);
    for _ in 0..30 {
        runtime.tick().unwrap();
    }
    assert_eq!(score(&runtime), Vec::<f64>::new());
    assert_eq!(runtime.values("rounds_clock").unwrap()[0], 1.0);
}

/// The files of `folder`, by their paths in it.
fn texts(folder: &Path, inside: &str, files: &mut BTreeMap<String, String>) {
    for entry in fs::read_dir(folder.join(inside)).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let path = if inside.is_empty() {
            name
        } else {
            format!("{inside}/{name}")
        };
        if entry.file_type().unwrap().is_dir() {
            texts(folder, &path, files);
        } else if !path.ends_with(".DS_Store") {
            // A model isn't text: its bytes as numbers.
            let text = String::from_utf8(fs::read(entry.path()).unwrap());
            files.insert(path, text.unwrap_or_else(|e| format!("{:?}", e.as_bytes())));
        }
    }
}

/// Arena plays the blocks of `blocks/` as they are, code above all. Besides the names of the
/// packages, only what these lists say differs.
#[test]
fn the_blocks_are_those_of_the_registry() {
    /// Documents to which arena adds lines, after a comment that says so.
    const ADDED_TO: [&str; 4] = [
        "fireball/entities/fireball_ability.yaml",
        "fireball/entities/mana_cost_effect.yaml",
        "lava/entities/lava_burn_effect.yaml",
        "rounds/entities/rounds_effects.yaml",
    ];
    /// Arena has the attributes of the first in a set of its own, and plays no match.
    const LEFT_OUT: [&str; 2] = [
        "entities/rounds_attribute_set.yaml",
        "entities/rounds_match.yaml",
    ];

    let blocks = loaded().blocks;
    assert_eq!(blocks.len(), 8);
    for block in blocks {
        let block = block.name;
        let (mut ours, mut theirs) = (BTreeMap::new(), BTreeMap::new());
        texts(&folder().join("blocks").join(&block), "", &mut ours);
        texts(&folder().join("../../blocks").join(&block), "", &mut theirs);
        if block == "rounds" {
            for left_out in LEFT_OUT {
                assert!(theirs.remove(left_out).is_some(), "{left_out}");
                let manifest = theirs.get_mut("block.toml").unwrap();
                *manifest = manifest.replace(&format!("    \"{left_out}\",\n"), "");
            }
        }
        assert!(ours.keys().eq(theirs.keys()), "the files of {block}");
        for (file, theirs) in theirs {
            let path = format!("{block}/{file}");
            let ours = ours[&file].replace("\"kepler-arena-block-", "\"kepler-block-");
            if ADDED_TO.contains(&path.as_str()) {
                // Each line of theirs is still there, in its order.
                let mut lines = ours.lines();
                let gone = theirs.lines().find(|line| !lines.any(|ours| ours == *line));
                assert_eq!(gone, None, "{path}");
                assert!(ours.contains("# Arena's change: "), "{path}");
            } else {
                assert_eq!(ours, theirs, "{path} isn't the registry's");
            }
        }
    }
}

/// The player puts the mapping's keys on the actions of a role, so each must be one it may send.
#[test]
fn the_look_and_the_roles_are_those_of_the_project() {
    let project = loaded();
    let roles: Vec<(&str, Option<u32>)> = (project.roles.iter())
        .map(|role| (role.name.as_str(), role.seats))
        .collect();
    assert_eq!(
        roles,
        [
            ("hero", Some(1)),
            ("goblin-mind", Some(2)),
            ("watcher", None)
        ]
    );
    // The hero, the goblins, and the lava, whose block brings its own.
    assert_eq!(project.figures.len(), 3);
    assert_eq!(
        project.figures[2].draws,
        kepler_project::Drawn::Region("LavaPit".into())
    );
    // A disc under each side, and a screen over it.
    assert_eq!(project.marks.len(), 4);
    assert_eq!(project.cameras[0].follow.as_deref(), Some("player-1"));
    assert_eq!(project.roles[1].camera.as_deref(), Some("goblin"));
    assert!(project.cameras[1].follows_own());
}

/// Each goblin-mind sees the goblin that its player drives: players 1 and 2 of mind_driver.
#[test]
fn each_goblin_mind_sees_its_own_goblin() {
    let mut runtime = native();
    assert!(runtime.seat(1, Some("goblin-mind")));
    assert!(runtime.seat(2, Some("goblin-mind")));
    assert_eq!(runtime.seat_entity(0), runtime.entity("player-1"));
    assert_eq!(runtime.seat_entity(1), runtime.entity("goblin-1"));
    assert_eq!(runtime.seat_entity(2), runtime.entity("goblin-2"));
    // The first leaves: the second still sees the goblin that it drives.
    assert!(runtime.seat(1, None));
    assert_eq!(runtime.seat_entity(2), runtime.entity("goblin-2"));
}

/// A sound whose file isn't there plays a placeholder and no error, so this looks for each.
#[test]
fn every_sound_of_the_project_is_there() {
    let table: toml::Table = toml::from_str(&loaded().sound_table.unwrap()).unwrap();
    let sounds = table["sound"].as_array().unwrap();
    assert!(!sounds.is_empty());
    for sound in sounds {
        let file = folder().join(sound["file"].as_str().unwrap());
        assert!(file.is_file(), "{}", file.display());
    }
}

/// The crates of the blocks, cooked as `kepler play` cooks them, run in the sandbox with the bits
/// of native code.
#[test]
fn the_cooked_blocks_play_with_the_bits_of_native_code() {
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("arena-project");
    let cook = Cook::new(out.join("build"), Store::new(out.join("store")));
    let code = BLOCKS.map(|(block, _)| {
        let manifest = format!("blocks/{block}/systems/{block}/Cargo.toml");
        let cooked = cook.cook(&folder().join(manifest)).unwrap();
        (block, cook.store().get(cooked.hash).unwrap().unwrap())
    });
    let cooked = || {
        let scripts = (code.iter()).map(|(block, code)| {
            let script = Script::wasm(&Engine::new(), code).unwrap();
            ((*block).to_owned(), (script, 1))
        });
        seated(Runtime::new(&loaded(), scripts.collect(), SEED).unwrap())
    };
    for file in ["goblin-hits-you.json", "rounds-hero-respawns.json"] {
        assert_eq!(
            play(&mut cooked(), file),
            play(&mut native(), file),
            "{file}"
        );
    }
    assert_eq!(
        walk_beside_a_despawned_goblin(cooked()),
        walk_beside_a_despawned_goblin(native())
    );
    let drift = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/sim/runtime/tests/project/blocks/drift/systems/drift/Cargo.toml");
    let drift = cook.cook(&drift).unwrap();
    let drift = cook.store().get(drift.hash).unwrap().unwrap();
    let wasm = |block: &str| {
        let found = code.iter().find(|(name, _)| *name == block);
        let code = found.map_or(&drift, |(_, code)| code);
        Script::wasm(&Engine::new(), code).unwrap()
    };
    assert_eq!(walk_after_a_drop(wasm), walk_after_a_drop(native_script));
}

/// Arena with the drift block of the runtime's tests, whose `Drop` despawns `goblin-1` in the
/// first tick, right before the walk.
fn dropping() -> Project {
    let mut project = loaded();
    let drift =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/sim/runtime/tests/project");
    let drift = kepler_project::load(&drift).unwrap_or_else(|p| panic!("{p:#?}"));
    let mut block = drift.blocks[0].clone();
    block.systems = vec!["Drop".into()];
    project.blocks.push(block);
    project.tick.push(kepler_project::SystemRef {
        block: "drift".into(),
        system: "Drop".into(),
    });
    let walk = kepler_project::Step::System(0);
    assert_eq!(project.tick[0].system, "Walk");
    let at = project.order.iter().position(|step| *step == walk).unwrap();
    let drop = kepler_project::Step::System(project.tick.len() - 1);
    project.order.insert(at, drop);
    let start = project
        .starts
        .iter_mut()
        .find(|s| s.placement == "goblin-1");
    let start = start.unwrap();
    start.components.insert("drift_drop".into(), vec![1.0]);
    project
}

/// Runs [`dropping`] with the blocks' systems from `script`, player 1 controlling `goblin-1`, and
/// the hero walking right. Where the hero stands after.
fn walk_after_a_drop(script: impl Fn(&str) -> Script) -> [f32; 3] {
    let names = BLOCKS.map(|(block, _)| block).into_iter().chain(["drift"]);
    let scripts = names.map(|block| (block.to_owned(), (script(block), 1)));
    let mut runtime = seated(Runtime::new(&dropping(), scripts.collect(), SEED).unwrap());
    assert!(runtime.seat(1, Some("goblin-mind")));
    let goblin = runtime.entity("goblin-1").unwrap();
    play(&mut runtime, "move-right.json");
    assert!(!runtime.world().contains(goblin));
    place(&runtime, "player-1")
}

/// A system despawns the goblin that player 1 controls, and the walk runs in the same tick: it
/// doesn't see the goblin, and walks the hero.
#[test]
fn the_walk_runs_after_a_despawn_in_the_same_tick() {
    let [x, _, _] = walk_after_a_drop(native_script);
    assert!((x - 5.0).abs() < 0.2, "{x}");
}

fn native_script(block: &str) -> Script {
    let found = BLOCKS.iter().find(|(name, _)| *name == block);
    let script = found.map_or(kepler_runtime_test_drift::SCRIPT, |(_, script)| *script);
    Script::native(script).unwrap()
}

/// Despawns the goblin that player 1 controls, then walks the hero right: the walk fails on no
/// entity that the world no longer has. What the playtest gave, and where the hero stands.
fn walk_beside_a_despawned_goblin(mut runtime: Runtime) -> (Played, [f32; 3]) {
    assert!(runtime.seat(1, Some("goblin-mind")));
    let goblin = runtime.entity("goblin-1").unwrap();
    runtime.tick().unwrap();
    assert!(runtime.world_mut().despawn(goblin));
    let played = play(&mut runtime, "move-right.json");
    assert_eq!(runtime.player_of(goblin), None);
    let saved = runtime.world().save().unwrap();
    runtime.world_mut().load(&saved).unwrap();
    runtime.tick().unwrap();
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    (played, place(&runtime, "player-1"))
}

#[test]
fn the_hero_walks_beside_a_despawned_goblin() {
    let (_, [x, _, _]) = walk_beside_a_despawned_goblin(native());
    assert!((x - 5.0).abs() < 0.2, "{x}");
}
