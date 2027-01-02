use kepler_ecs::{Component, World};
use kepler_replay::ugas::{Input, Refusal, Scene, Ugas, Wrong};
use kepler_replay::{
    Diverged, FORMAT, Fork, Game, Header, Recorder, Refused, Replay, Snapshot, Timed, Unreadable,
    What, game_of, play,
};
use kepler_ugas::Rejected;
use serde::{Deserialize, Serialize};

fn scene() -> Scene {
    serde_json::from_str(
        r#"{
            "effects": [
                {"name": "GE_Burn", "duration": {"seconds": 3.0}, "period": {"seconds": 0.5},
                 "modifiers": [{"attribute": "Health", "operation": "add", "value": -5.0}],
                 "granted_tags": ["State.Burning"]},
                {"name": "GE_Armor", "duration": "infinite",
                 "modifiers": [{"attribute": "Armor", "operation": "multiply", "value": 2.0},
                               {"attribute": "Armor", "operation": "add_post", "value": 1.0}]},
                {"name": "GE_Heal", "period": {"seconds": 1.0, "execute_on_application": true},
                 "duration": "infinite",
                 "modifiers": [{"attribute": "Health", "operation": "add", "value": 1.0}]},
                {"name": "GE_Reset", "modifiers": [{"attribute": "Health", "operation": "override", "value": 50.0}]},
                {"name": "GE_Huge", "modifiers": [{"attribute": "Health", "operation": "multiply", "value": 1e300}]}
            ],
            "controllers": [{"name": "GC_Walker", "attributes": [
                {"name": "Health", "base": 100.0, "min": 0.0},
                {"name": "Armor", "base": 3.0, "max": 1000.0}
            ]}],
            "entities": [{"name": "walker", "controller": "GC_Walker"},
                         {"name": "foe", "controller": "GC_Walker"}]
        }"#,
    )
    .unwrap()
}

fn apply(effect: &str, to: &str) -> Input {
    Input::Apply {
        effect: effect.into(),
        to: to.into(),
        level: None,
    }
}

fn header(scene: &Scene) -> Header {
    Header {
        build: 1,
        content: scene.hash().unwrap(),
        scripts: 0,
        seed: 7,
    }
}

/// A run with inputs at several ticks, two at one of them.
fn record(scene: &Scene) -> Replay<Input> {
    let mut recorder = Recorder::new(Ugas::new(scene, 7).unwrap(), header(scene), 30);
    recorder.input(apply("GE_Burn", "walker")).unwrap();
    recorder.advance(40).unwrap();
    recorder.input(apply("GE_Armor", "foe")).unwrap();
    recorder.input(apply("GE_Heal", "walker")).unwrap();
    recorder.advance(50).unwrap();
    assert_eq!(recorder.tick(), 90);
    assert_eq!(recorder.game().observe("foe.Armor").unwrap(), 7.0);
    recorder.input(apply("GE_Reset", "foe")).unwrap();
    recorder.finish().unwrap().0
}

fn fresh(scene: &Scene) -> impl Fn() -> Ugas + '_ {
    move || Ugas::new(scene, 7).unwrap()
}

#[test]
fn a_run_plays_again_with_equal_hashes() {
    let scene = scene();
    let replay = record(&scene);
    assert_eq!(replay.ticks(), 90);
    assert_eq!(replay.hashes.len(), 91);
    assert_eq!(
        replay.snapshots.iter().map(|s| s.tick).collect::<Vec<_>>(),
        [0, 30, 60, 90]
    );
    assert_eq!(replay.inputs_at(40).count(), 2);
    assert_eq!(replay.inputs_at(41).count(), 0);

    let replay = Replay::<Input>::from_bytes(&replay.to_bytes().unwrap()).unwrap();
    replay.fits(&header(&scene)).unwrap();
    let game = play(&replay, fresh(&scene)(), fresh(&scene)).unwrap();
    // The input at the last tick counts too.
    assert_eq!(game.observe("foe.Health").unwrap(), 50.0);
    assert_eq!(game.observe("foe.Armor.base").unwrap(), 3.0);
    // Two executions of the burn, and the heal as it was applied.
    assert_eq!(game.observe("walker.Health").unwrap(), 100.0 - 10.0 + 1.0);
}

#[test]
fn the_same_run_gives_the_same_bytes() {
    let scene = scene();
    assert_eq!(
        record(&scene).to_bytes().unwrap(),
        record(&scene).to_bytes().unwrap()
    );
}

#[test]
fn a_replay_from_another_build_content_or_scripts_is_refused() {
    let scene = scene();
    let replay = record(&scene);
    let here = header(&scene);
    for (what, change) in [
        (What::Build, Header { build: 2, ..here }),
        (What::Content, Header { content: 3, ..here }),
        (What::Scripts, Header { scripts: 4, ..here }),
    ] {
        let refused = replay.fits(&change).unwrap_err();
        assert_eq!(refused.what, what);
        assert_eq!(refused.recorded, replay.header.field(what));
    }
    // The seed comes with the replay.
    replay.fits(&Header { seed: 9, ..here }).unwrap();

    let mut other = scene.clone();
    other.controllers[0].attributes[0].base = 20.0;
    let refused = replay.fits(&header(&other)).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!(
            "the replay was recorded with content {:016x}, and this is content {:016x}: play it \
             with the content that it was recorded with",
            refused.recorded, refused.here
        )
    );
    let build = Refused {
        what: What::Build,
        recorded: 1,
        here: 2,
    };
    assert!(build.to_string().contains("build 0000000000000001"));
    assert!(
        build
            .to_string()
            .ends_with("play it with the build that recorded it")
    );
    let scripts = Refused {
        what: What::Scripts,
        ..build
    };
    assert!(scripts.to_string().contains("with the scripts"));
}

trait Field {
    fn field(self, what: What) -> u64;
}

impl Field for Header {
    fn field(self, what: What) -> u64 {
        match what {
            What::Build => self.build,
            What::Content => self.content,
            What::Scripts => self.scripts,
        }
    }
}

#[test]
fn a_damaged_file_is_refused() {
    let scene = scene();
    let bytes = record(&scene).to_bytes().unwrap();
    let read = |bytes: &[u8]| Replay::<Input>::from_bytes(bytes).unwrap_err();

    assert_eq!(read(&bytes[..10]), Unreadable::NotAReplay);
    assert_eq!(read(b"a text file, not a replay"), Unreadable::NotAReplay);

    let mut newer = bytes.clone();
    newer[4..8].copy_from_slice(&(FORMAT + 1).to_le_bytes());
    assert_eq!(read(&newer), Unreadable::Format(FORMAT + 1));
    assert_eq!(
        read(&newer).to_string(),
        format!(
            "the replay has format {}, and this build reads format {FORMAT}",
            FORMAT + 1
        )
    );

    let mut flipped = bytes.clone();
    *flipped.last_mut().unwrap() ^= 1;
    assert_eq!(
        read(&flipped).to_string(),
        "the replay is damaged: its checksum is wrong"
    );
    assert_eq!(read(&bytes[..10]).to_string(), "not a replay file");
    for bad in [&bytes[..10], &newer, &flipped] {
        assert_eq!(game_of(bad).unwrap_err(), read(bad));
    }

    // Inputs of another game.
    assert!(matches!(
        Replay::<u8>::from_bytes(&bytes).unwrap_err(),
        Unreadable::Damaged(_)
    ));
}

#[test]
fn a_file_says_which_game_it_is_of() {
    let replay = record(&scene());
    assert_eq!(replay.game, "scene");
    assert_eq!(game_of(&replay.to_bytes().unwrap()).unwrap(), "scene");
    // Also if this program doesn't know the game, and so not its inputs.
    let mut recorder = Recorder::new(Falling::new(), header(&scene()), 1);
    recorder.input(0.5).unwrap();
    let falling = recorder.finish().unwrap().0.to_bytes().unwrap();
    assert_eq!(game_of(&falling).unwrap(), "falling");
}

/// Bytes with a right checksum, whose content breaks a rule.
fn invalid(change: impl FnOnce(&mut Replay<Input>)) -> String {
    let scene = scene();
    let mut replay = record(&scene);
    change(&mut replay);
    match Replay::<Input>::from_bytes(&replay.to_bytes().unwrap()) {
        Err(Unreadable::Damaged(why)) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_file_that_breaks_a_rule_is_refused() {
    assert_eq!(invalid(|r| r.hashes.clear()), "it has no hash");
    assert_eq!(
        invalid(|r| r.inputs.swap(0, 1)),
        "its inputs are out of order"
    );
    assert_eq!(
        invalid(|r| r.inputs.last_mut().unwrap().tick = 91),
        "an input comes after the last tick"
    );
    assert_eq!(
        invalid(|r| r.snapshots.swap(0, 1)),
        "its snapshots are out of order"
    );
    assert_eq!(
        invalid(|r| r.snapshots.last_mut().unwrap().tick = 91),
        "a snapshot comes after the last tick"
    );
}

#[test]
fn bytes_after_the_end_are_refused() {
    // A replay of `u8` inputs reads as one of `()` inputs with bytes left over.
    let replay = Replay::<u8> {
        game: String::new(),
        header: Header {
            build: 0,
            content: 0,
            scripts: 0,
            seed: 0,
        },
        origin: None,
        inputs: vec![Timed { tick: 0, input: 5 }],
        snapshots: Vec::new(),
        hashes: vec![0],
    };
    let bytes = replay.to_bytes().unwrap();
    assert!(matches!(
        Replay::<bool>::from_bytes(&bytes),
        Err(Unreadable::Damaged(_))
    ));
    assert_eq!(Replay::<u8>::from_bytes(&bytes).unwrap(), replay);
}

/// The checksum only finds accidents, so each file is also tried with a right one. Every length and
/// tag of the format gets a wrong value here. The codec refuses a length above the bytes that are
/// left, so a wrong one costs no memory.
#[test]
fn no_damage_panics() {
    let scene = scene();
    let mut recorder = Recorder::new(Ugas::new(&scene, 7).unwrap(), header(&scene), 2);
    recorder.input(apply("GE_Burn", "walker")).unwrap();
    recorder.advance(3).unwrap();
    let replay = recorder.finish().unwrap().0;
    // A branch has all that a plain run has, and its origin.
    let fork = Fork::new(&replay, fresh(&scene)(), 1).unwrap();
    let mut branch = fork.start(fresh(&scene)(), header(&scene), 2).unwrap();
    branch.input(apply("GE_Armor", "walker")).unwrap();
    branch.follow(&replay).unwrap();
    let replay = branch.finish().unwrap().0;
    let bytes = replay.to_bytes().unwrap();
    let sealed = |mut bytes: Vec<u8>| {
        let sum = xxhash_rust::xxh3::xxh3_64(&bytes[16..]);
        bytes[8..16].copy_from_slice(&sum.to_le_bytes());
        bytes
    };

    for length in 0..bytes.len() {
        let cut = bytes[..length].to_vec();
        assert!(Replay::<Input>::from_bytes(&cut).is_err(), "{length}");
        if length >= 16 {
            let cut = Replay::<Input>::from_bytes(&sealed(cut));
            assert!(matches!(cut, Err(Unreadable::Damaged(_))), "{length}");
        }
    }
    for at in 0..bytes.len() {
        for flip in [0x01, 0x80, 0xff] {
            let mut changed = bytes.clone();
            changed[at] ^= flip;
            assert!(Replay::<Input>::from_bytes(&changed).is_err(), "{at}");
            if at < 16 {
                continue;
            }
            // It may read as another replay. Playing that must not panic either.
            if let Ok(other) = Replay::<Input>::from_bytes(&sealed(changed)) {
                assert_ne!(other, replay, "{at}");
                let _ = play(&other, fresh(&scene)(), fresh(&scene));
            }
        }
    }
}

#[test]
fn a_changed_hash_names_its_tick() {
    let scene = scene();
    let mut replay = record(&scene);
    replay.hashes[41] ^= 1;
    let diverged = play(&replay, fresh(&scene)(), fresh(&scene)).err().unwrap();
    let Diverged::Hash {
        tick,
        recorded,
        now,
    } = diverged
    else {
        panic!("{diverged:?}")
    };
    assert_eq!((tick, recorded ^ 1), (41, now));
    assert_eq!(
        diverged.to_string(),
        format!("tick 41: the state hash is {now:016x}, and it was {recorded:016x}")
    );
}

#[test]
fn other_content_diverges() {
    let scene = scene();
    let replay = record(&scene);
    let mut other = scene.clone();
    other.effects[0].modifiers[0].value = -20.0;
    let diverged = play(&replay, Ugas::new(&other, 7).unwrap(), fresh(&other));
    // The first execution is due half a second in, and the tick after it runs it.
    assert!(
        matches!(diverged, Err(Diverged::Hash { tick: 31, .. })),
        "{:?}",
        diverged.err()
    );
}

#[test]
fn an_input_that_the_game_refuses_diverges() {
    let scene = scene();
    let mut replay = record(&scene);
    replay.inputs[0].input = apply("GE_Burn", "nobody");
    let diverged = play(&replay, fresh(&scene)(), fresh(&scene)).err().unwrap();
    assert_eq!(
        diverged,
        Diverged::Input {
            tick: 0,
            error: Wrong::NoEntity("nobody".into())
        }
    );
    assert_eq!(
        diverged.to_string(),
        "tick 0: an input was refused: no entity is named `nobody`"
    );
}

#[test]
fn a_wrong_snapshot_diverges() {
    let scene = scene();
    let replay = record(&scene);

    let mut swapped = replay.clone();
    let first = swapped.snapshots[0].bytes.clone();
    swapped.snapshots[1].bytes = first;
    let diverged = play(&swapped, fresh(&scene)(), fresh(&scene))
        .err()
        .unwrap();
    assert_eq!(
        diverged.to_string(),
        "tick 30: the snapshot is one of tick 0"
    );

    // Tick 30 of a run without inputs.
    let mut other = replay.clone();
    other.snapshots[1].bytes = {
        let mut game = fresh(&scene)();
        for _ in 0..30 {
            game.tick().unwrap();
        }
        game.world().save().unwrap()
    };
    let diverged = play(&other, fresh(&scene)(), fresh(&scene)).err().unwrap();
    assert!(matches!(diverged, Diverged::Snapshot { tick: 30, .. }));
    assert!(
        diverged
            .to_string()
            .starts_with("tick 30: the snapshot has hash ")
    );

    let mut damaged = replay.clone();
    damaged.snapshots[2].bytes.truncate(3);
    let diverged = play(&damaged, fresh(&scene)(), fresh(&scene))
        .err()
        .unwrap();
    assert_eq!(
        diverged.to_string(),
        "tick 60: the snapshot doesn't load: not a snapshot of this version, or damaged"
    );

    let mut late = replay;
    late.snapshots.push(Snapshot {
        tick: 95,
        bytes: Vec::new(),
    });
    late.snapshots[4].bytes = {
        let mut game = fresh(&scene)();
        game.world_mut().load(&late.snapshots[3].bytes).unwrap();
        for _ in 90..95 {
            game.tick().unwrap();
        }
        game.world().save().unwrap()
    };
    let diverged = play(&late, fresh(&scene)(), fresh(&scene)).err().unwrap();
    assert_eq!(
        diverged.to_string(),
        "tick 95: the snapshot comes after the last tick"
    );
}

#[test]
fn no_snapshots_with_zero() {
    let scene = scene();
    let mut recorder = Recorder::new(Ugas::new(&scene, 7).unwrap(), header(&scene), 0);
    recorder.advance(5).unwrap();
    let (replay, _) = recorder.finish().unwrap();
    assert!(replay.snapshots.is_empty());
    assert_eq!(replay.hashes.len(), 6);
}

#[test]
fn a_refused_input_is_not_recorded() {
    let scene = scene();
    let mut recorder = Recorder::new(Ugas::new(&scene, 7).unwrap(), header(&scene), 0);
    assert_eq!(
        recorder.input(apply("GE_Nothing", "walker")).unwrap_err(),
        Wrong::NoEffect("GE_Nothing".into())
    );
    assert_eq!(
        recorder.input(apply("GE_Burn", "nobody")).unwrap_err(),
        Wrong::NoEntity("nobody".into())
    );
    let (replay, _) = recorder.finish().unwrap();
    assert!(replay.inputs.is_empty());
}

#[test]
fn what_ugas_rejects_is_recorded() {
    let scene = scene();
    let mut recorder = Recorder::new(Ugas::new(&scene, 7).unwrap(), header(&scene), 0);
    recorder.input(apply("GE_Huge", "walker")).unwrap();
    assert_eq!(recorder.game().rejected(), None);
    recorder.input(apply("GE_Huge", "walker")).unwrap();
    assert!(matches!(
        recorder.game().rejected(),
        Some(Refusal::Effect(Rejected::Overflow(_)))
    ));
    recorder
        .input(Input::Apply {
            effect: "GE_Burn".into(),
            to: "walker".into(),
            level: Some(2.try_into().unwrap()),
        })
        .unwrap();
    assert_eq!(recorder.game().rejected(), None);
    let (replay, _) = recorder.finish().unwrap();
    assert_eq!(replay.inputs.len(), 3);
    play(&replay, fresh(&scene)(), fresh(&scene)).unwrap();
}

#[test]
fn a_scene_that_cannot_start() {
    let mut twice = scene();
    twice.entities[1].name = "walker".into();
    assert_eq!(
        Ugas::new(&twice, 0).err().unwrap().to_string(),
        "two entities are named `walker`"
    );

    let mut missing = scene();
    missing.entities[1].controller = "GC_Gone".into();
    assert_eq!(
        Ugas::new(&missing, 0).err().unwrap().to_string(),
        "no controller is named `GC_Gone`"
    );

    let mut wrong = scene();
    wrong.effects.push(wrong.effects[0].clone());
    let error = Ugas::new(&wrong, 0).err().unwrap();
    assert!(matches!(error, Wrong::Content(_)));
    assert!(error.to_string().starts_with("the content is wrong: "));

    let mut nan = scene();
    nan.controllers[0].attributes[0].base = f64::NAN;
    assert!(nan.hash().is_err());
}

#[test]
fn observing_a_value_that_is_not_there() {
    let game = Ugas::new(&scene(), 0).unwrap();
    assert_eq!(game.observe("walker.Health").unwrap(), 100.0);
    assert_eq!(game.observe("walker.Armor.base").unwrap(), 3.0);
    assert_eq!(
        game.observe("nobody.Health").unwrap_err(),
        Wrong::NoEntity("nobody".into())
    );
    for path in ["walker", "walker.Energy", "walker.Energy.base"] {
        let error = game.observe(path).unwrap_err();
        assert_eq!(error, Wrong::NoValue(path.into()));
        assert!(
            error
                .to_string()
                .starts_with(&format!("`{path}` is no value"))
        );
    }
    assert_eq!(
        Wrong::NoEffect("GE_X".into()).to_string(),
        "no effect is named `GE_X`"
    );
}

#[test]
fn the_content_hash_follows_every_change() {
    let scene = scene();
    let mut seen = vec![scene.hash().unwrap()];
    let mut renamed = scene.clone();
    renamed.entities[0].name = "ada".into();
    let mut faster = scene.clone();
    faster.effects[0].period.as_mut().unwrap().seconds = 0.25;
    let mut empty = scene.clone();
    empty.effects.clear();
    for other in [renamed, faster, empty, Scene::default()] {
        let hash = other.hash().unwrap();
        assert!(!seen.contains(&hash));
        seen.push(hash);
    }
}

/// A game whose state can go wrong, for the errors of a tick.
struct Falling {
    world: World,
    ball: kepler_ecs::Entity,
}

#[derive(Serialize, Deserialize)]
struct Height(f64);

impl Component for Height {
    const NAME: &str = "test.height";
}

impl Falling {
    fn new() -> Self {
        let mut world = World::new();
        world.register::<Height>();
        let ball = world.spawn();
        world.insert(ball, Height(1.0));
        Self { world, ball }
    }
}

impl Game for Falling {
    const NAME: &'static str = "falling";

    type Input = f64;
    type Error = String;

    fn input(&mut self, input: &f64) -> Result<(), String> {
        self.world.write::<Height>().get_mut(self.ball).unwrap().0 = *input;
        Ok(())
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        let mut schedule = kepler_ecs::Schedule::new();
        schedule.add("fall", |world| {
            for (_, h) in world.write::<Height>().iter_mut() {
                h.0 /= 0.5 - 0.5 * (h.0 - 1.0);
            }
        });
        schedule.tick(&mut self.world)
    }

    fn world(&self) -> &World {
        &self.world
    }

    fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }
}

#[test]
fn a_tick_that_writes_a_nan_ends_the_run() {
    let header = Header {
        build: 0,
        content: 0,
        scripts: 0,
        seed: 0,
    };
    let mut recorder = Recorder::new(Falling::new(), header, 1);
    recorder.input(0.0).unwrap();
    recorder.advance(2).unwrap();
    let (mut replay, _) = recorder.finish().unwrap();
    play(&replay, Falling::new(), Falling::new).unwrap();

    // At height 2 the fall divides by zero.
    let mut recorder = Recorder::new(Falling::new(), header, 1);
    recorder.input(2.0).unwrap();
    let error = recorder.advance(1).unwrap_err();
    assert!(matches!(error, kepler_ecs::Error::NonFinite { .. }));

    replay.inputs[0].input = 2.0;
    let diverged = play(&replay, Falling::new(), Falling::new).err().unwrap();
    assert!(matches!(diverged, Diverged::Hash { tick: 0, .. }));
    replay.hashes[0] = {
        let mut game = Falling::new();
        game.input(&2.0).unwrap();
        game.world().hash().unwrap()
    };
    let diverged = play(&replay, Falling::new(), Falling::new).err().unwrap();
    assert!(matches!(diverged, Diverged::State { tick: 0, .. }));
    assert_eq!(
        diverged.to_string(),
        "tick 0: system `fall` wrote a NaN or an infinity to `test.height`"
    );
}

/// The build is the same on every platform: it comes from the version alone.
#[test]
fn the_build_is_the_hash_of_the_version() {
    let version = concat!("kepler ", env!("CARGO_PKG_VERSION"));
    assert_eq!(
        kepler_replay::build(),
        xxhash_rust::xxh3::xxh3_64(version.as_bytes())
    );
}

/// Each entity's random stream follows from the seed and its name, also at the ends of the seeds.
#[test]
fn each_name_has_its_own_stream_for_every_seed() {
    let alone = |name: &str| {
        let mut scene = scene();
        scene.entities.retain(|e| e.name == "walker");
        scene.entities[0].name = name.into();
        scene
    };
    let (walker, foe) = (alone("walker"), alone("foe"));
    let hash = |scene: &Scene, seed| Ugas::new(scene, seed).unwrap().world().hash().unwrap();
    for seed in [0, 7, u64::MAX] {
        assert_ne!(hash(&walker, seed), hash(&foe, seed), "seed {seed}");
        assert_ne!(hash(&walker, seed), hash(&walker, seed ^ 1), "seed {seed}");
    }
}
