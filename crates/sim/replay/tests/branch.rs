//! Branches of a run, and how two runs differ.

use kepler_ecs::{Component, Entity, Schedule, World};
use kepler_replay::ugas::{Input, Scene, Stage, Ugas, Wrong};
use kepler_replay::{
    Diverged, Fork, Game, Header, Place, Reading, Recorder, Replay, Shared, Timed, Unreadable,
    Value, compare, differences, play, seek,
};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::rc::Rc;

fn scene(damage: f64) -> Scene {
    let text = r#"{
        "effects": [
            {"name": "GE_Burn", "duration": {"seconds": 3.0}, "period": {"seconds": 0.5},
             "modifiers": [{"attribute": "Health", "operation": "add", "value": DAMAGE}]},
            {"name": "GE_Armor", "duration": "infinite",
             "modifiers": [{"attribute": "Armor", "operation": "multiply", "value": 2.0}]},
            {"name": "GE_Vast", "duration": "infinite",
             "modifiers": [{"attribute": "Armor", "operation": "multiply", "value": 1e300}]}
        ],
        "controllers": [{"name": "GC_Walker", "attributes": [
            {"name": "Health", "base": 100.0, "min": 0.0}, {"name": "Armor", "base": 3.0}]}],
        "entities": [{"name": "walker", "controller": "GC_Walker"},
                     {"name": "foe", "controller": "GC_Walker"}]
    }"#;
    serde_json::from_str(&text.replace("DAMAGE", &(-damage).to_string())).unwrap()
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

fn fresh(scene: &Scene) -> Ugas {
    Ugas::new(scene, 7).unwrap()
}

/// The walker burns from tick 0, and the foe from tick 50. The last tick is 100.
fn record(scene: &Scene, every: u64) -> Replay<Input> {
    let mut recorder = Recorder::new(fresh(scene), header(scene), every);
    recorder.input(apply("GE_Burn", "walker")).unwrap();
    recorder.advance(50).unwrap();
    recorder.input(apply("GE_Burn", "foe")).unwrap();
    recorder.advance(50).unwrap();
    recorder.finish().unwrap().0
}

fn fork(replay: &Replay<Input>, scene: &Scene, tick: u64) -> Fork {
    Fork::new(replay, fresh(scene), tick).unwrap()
}

fn read(replay: &Replay<Input>) -> Replay<Input> {
    Replay::from_bytes(&replay.to_bytes().unwrap()).unwrap()
}

#[test]
fn a_branch_that_changes_nothing_is_the_same_run() {
    let scene = scene(5.0);
    for every in [0, 30] {
        let replay = record(&scene, every);
        for tick in [0, 29, 30, 31, 50, 99, 100] {
            let fork = fork(&replay, &scene, tick);
            let mut branch = fork.start(fresh(&scene), header(&scene), every).unwrap();
            assert_eq!(branch.tick(), tick);
            branch.follow(&replay).unwrap();
            let (branch, _) = branch.finish().unwrap();
            assert_eq!((branch.first(), branch.last()), (tick, 100));
            assert_eq!(branch.ticks(), 100 - tick);
            assert_eq!(branch.hashes, replay.hashes[tick as usize..]);
            let shared = Shared {
                first: tick,
                last: 100,
                differs: None,
            };
            assert_eq!(compare(&replay, &branch), Some(shared));
            assert_eq!(compare(&branch, &replay), Some(shared));
        }
    }
}

/// "What if damage were 20?"
#[test]
fn a_branch_goes_on_with_other_content() {
    let (weak, strong) = (scene(5.0), scene(20.0));
    let replay = record(&weak, 30);
    // One execution of the first burn has happened.
    let fork = fork(&replay, &weak, 40);
    let mut branch = fork.start(fresh(&strong), header(&strong), 30).unwrap();
    branch.follow(&replay).unwrap();
    let (branch, game) = branch.finish().unwrap();
    assert_eq!(
        game.observe("walker.Health").unwrap(),
        100.0 - 5.0 - 2.0 * 20.0
    );
    assert_eq!(game.observe("foe.Health").unwrap(), 100.0 - 20.0);

    // It says where it comes from, also in the file.
    let branch = read(&branch);
    let origin = branch.origin.as_ref().unwrap();
    assert_eq!((origin.run, origin.tick), (replay.id().unwrap(), 40));
    assert_eq!(origin.header, header(&weak));
    assert_eq!(branch.header, header(&strong));
    assert_eq!(origin, fork.origin());
    assert_ne!(branch.id().unwrap(), replay.id().unwrap());

    // It plays again with the new content, and not with the old one.
    let ticks: Vec<u64> = branch.snapshots.iter().map(|s| s.tick).collect();
    assert_eq!(ticks, [60, 90]);
    let again = play(&branch, fresh(&strong), || fresh(&strong)).unwrap();
    assert_eq!(again.observe("walker.Health").unwrap(), 55.0);
    branch.fits(&header(&weak)).unwrap_err();
    // The second execution is due one second in.
    let old = play(&branch, fresh(&weak), || fresh(&weak)).err().unwrap();
    assert!(matches!(old, Diverged::Hash { tick: 61, .. }), "{old}");
}

#[test]
fn a_branch_goes_on_with_other_inputs() {
    let scene = scene(5.0);
    let replay = record(&scene, 30);
    let fork = fork(&replay, &scene, 50);
    let mut branch = fork.start(fresh(&scene), header(&scene), 30).unwrap();
    // The input that the run had at this tick is there already, and this one comes after it.
    branch.input(apply("GE_Armor", "walker")).unwrap();
    branch.advance(31).unwrap();
    branch.input(apply("GE_Armor", "foe")).unwrap();
    let (branch, game) = branch.finish().unwrap();
    assert_eq!(game.observe("walker.Armor").unwrap(), 6.0);
    assert_eq!(game.observe("foe.Health").unwrap(), 95.0);
    let ticks: Vec<u64> = branch.inputs.iter().map(|i| i.tick).collect();
    assert_eq!(ticks, [50, 81]);
    let branch = read(&branch);
    play(&branch, fresh(&scene), || fresh(&scene)).unwrap();

    // A branch of a branch, before and after its first snapshot.
    for tick in [55, 70] {
        let second = Fork::new(&branch, fresh(&scene), tick).unwrap();
        assert_eq!(second.origin().run, branch.id().unwrap());
        let mut second = second.start(fresh(&scene), header(&scene), 0).unwrap();
        second.follow(&branch).unwrap();
        let (second, _) = second.finish().unwrap();
        assert_eq!(second.hashes, branch.hashes[tick as usize - 50..]);
    }
}

#[test]
fn seek_stops_after_the_inputs_of_its_tick() {
    let scene = scene(5.0);
    let replay = record(&scene, 30);
    for tick in [0, 30, 49, 50, 100] {
        let game = seek(&replay, fresh(&scene), tick).unwrap();
        assert_eq!(game.world().tick(), tick);
        assert_eq!(Some(game.world().hash().unwrap()), replay.hash_at(tick));
    }
    let error = seek(&replay, fresh(&scene), 101).err().unwrap();
    assert_eq!(
        error.to_string(),
        "the run has no tick 101: it goes from tick 0 to 100"
    );
    let branch = fork(&replay, &scene, 40)
        .start(fresh(&scene), header(&scene), 0)
        .unwrap();
    let (branch, _) = branch.finish().unwrap();
    assert!(matches!(
        seek(&branch, fresh(&scene), 39),
        Err(Diverged::NoTick {
            tick: 39,
            first: 40,
            last: 40
        })
    ));
}

#[test]
fn seek_finds_a_wrong_hash_or_snapshot() {
    let scene = scene(5.0);
    let mut replay = record(&scene, 30);
    replay.hashes[35] ^= 1;
    let error = seek(&replay, fresh(&scene), 40).err().unwrap();
    assert!(matches!(error, Diverged::Hash { tick: 35, .. }), "{error}");
    // From the snapshot of tick 60, the wrong tick isn't on the way.
    seek(&replay, fresh(&scene), 70).unwrap();
    replay.hashes[60] ^= 1;
    let error = seek(&replay, fresh(&scene), 70).err().unwrap();
    assert!(
        matches!(error, Diverged::Snapshot { tick: 60, .. }),
        "{error}"
    );
}

#[test]
fn a_branch_needs_the_content_that_its_state_refers_to() {
    let scene = scene(5.0);
    let replay = record(&scene, 30);
    let fork = fork(&replay, &scene, 40);
    let mut without = scene.clone();
    without.effects.remove(0);
    let error = fork
        .start(fresh(&without), header(&without), 0)
        .err()
        .unwrap();
    assert!(
        error
            .to_string()
            .starts_with("tick 40: the snapshot doesn't fit: the content lacks Effect("),
        "{error}"
    );
    // The input at tick 50 needs an effect that nothing refers to at tick 45.
    let mut late = Recorder::new(fresh(&scene), header(&scene), 0);
    late.advance(50).unwrap();
    late.input(apply("GE_Burn", "foe")).unwrap();
    let (late, _) = late.finish().unwrap();
    let fork = Fork::new(&late, fresh(&scene), 45).unwrap();
    let mut branch = fork.start(fresh(&without), header(&without), 0).unwrap();
    assert_eq!(
        branch.follow(&late).unwrap_err(),
        Diverged::Input {
            tick: 50,
            error: Wrong::NoEffect("GE_Burn".into())
        }
    );
}

#[test]
fn a_scene_cannot_change_what_the_state_holds() {
    let before = scene(5.0);
    scene(20.0).can_follow(&before).unwrap();
    let mut bounds = before.clone();
    bounds.controllers[0].attributes[0].max = Some(50.0);
    bounds.can_follow(&before).unwrap();
    // Nobody uses it.
    let mut unused = before.clone();
    unused.controllers.push(kepler_replay::ugas::Controller {
        name: "GC_New".into(),
        attributes: vec![],
        abilities: vec![],
    });
    unused.can_follow(&before).unwrap();

    let mut renamed = before.clone();
    renamed.entities[0].name = "ada".into();
    assert_eq!(
        renamed.can_follow(&before).unwrap_err().to_string(),
        "a run that goes on can't change the entities: the state has them since tick 0. Play the \
         changed script from the start instead"
    );
    let (mut base, mut name, mut gone) = (before.clone(), before.clone(), before.clone());
    base.controllers[0].attributes[1].base = 4.0;
    name.controllers[0].attributes[1].name = "Shield".into();
    gone.controllers.clear();
    for changed in [base, name, gone] {
        let what = "the attributes of `GC_Walker` or their base values";
        assert_eq!(
            changed.can_follow(&before),
            Err(Wrong::InState(what.into()))
        );
    }
}

fn broken(change: impl FnOnce(&mut Replay<Input>)) -> String {
    let scene = scene(5.0);
    let replay = record(&scene, 30);
    let mut branch = fork(&replay, &scene, 40)
        .start(fresh(&scene), header(&scene), 30)
        .unwrap();
    branch.follow(&replay).unwrap();
    let (mut branch, _) = branch.finish().unwrap();
    change(&mut branch);
    match Replay::<Input>::from_bytes(&branch.to_bytes().unwrap()) {
        Err(Unreadable::Damaged(why)) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_branch_file_that_breaks_a_rule_is_refused() {
    assert_eq!(
        broken(|r| r.inputs[0].tick = 39),
        "an input comes before the first tick"
    );
    assert_eq!(
        broken(|r| r.snapshots[0].tick = 39),
        "a snapshot comes before the first tick"
    );
    assert_eq!(
        broken(|r| r.origin.as_mut().unwrap().tick = u64::MAX - 1),
        "its ticks are too high"
    );
}

#[test]
fn a_wrong_origin_diverges() {
    let scene = scene(5.0);
    let replay = record(&scene, 30);
    let branch = fork(&replay, &scene, 40)
        .start(fresh(&scene), header(&scene), 0)
        .unwrap();
    let (branch, _) = branch.finish().unwrap();
    let played = |branch| play(&branch, fresh(&scene), || fresh(&scene)).err();

    let mut cut = branch.clone();
    cut.origin.as_mut().unwrap().state.truncate(20);
    assert_eq!(
        played(cut).unwrap().to_string(),
        "tick 40: the snapshot doesn't load: not a snapshot of this version, or damaged"
    );
    let mut moved = branch.clone();
    moved.origin.as_mut().unwrap().tick = 41;
    assert_eq!(
        played(moved).unwrap().to_string(),
        "tick 41: the snapshot is one of tick 40"
    );
    assert!(played(branch).is_none());
}

/// A ball at this height turns into a NaN in the next tick.
const BURSTS: f64 = 13.0;
/// The game can't go on from a state with this height.
const UNKNOWN: f64 = 99.0;

/// Counts the ticks that all copies of the game run.
struct Counting {
    world: World,
    ball: Entity,
    ticks: Rc<Cell<u32>>,
}

#[derive(Serialize, Deserialize)]
struct Height(f64);

impl Component for Height {
    const NAME: &str = "test.height";
}

impl Counting {
    fn new(ticks: &Rc<Cell<u32>>) -> Self {
        let mut world = World::new();
        world.register::<Height>();
        let ball = world.spawn();
        world.insert(ball, Height(1.0));
        Self {
            world,
            ball,
            ticks: Rc::clone(ticks),
        }
    }
}

impl Game for Counting {
    const NAME: &'static str = "counting";

    type Input = f64;
    type Error = String;

    fn input(&mut self, input: &f64) -> Result<(), String> {
        if *input < 0.0 {
            return Err("below the ground".into());
        }
        self.world.write::<Height>().get_mut(self.ball).unwrap().0 = *input;
        Ok(())
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        self.ticks.set(self.ticks.get() + 1);
        let mut schedule = Schedule::new();
        schedule.add("burst", |world| {
            for (_, height) in world.write::<Height>().iter_mut() {
                if height.0 == BURSTS {
                    height.0 = f64::NAN;
                }
            }
        });
        schedule.tick(&mut self.world)
    }

    fn check(&self) -> Result<(), String> {
        let is_known = self.world.read::<Height>().get(self.ball).unwrap().0 != UNKNOWN;
        is_known.then_some(()).ok_or("an unknown height".into())
    }

    fn world(&self) -> &World {
        &self.world
    }

    fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }
}

const PLAIN: Header = Header {
    build: 0,
    content: 0,
    scripts: 0,
    seed: 0,
};

#[test]
fn a_fork_runs_no_tick_before_the_nearest_snapshot() {
    let ticks = Rc::new(Cell::new(0));
    let mut recorder = Recorder::new(Counting::new(&ticks), PLAIN, 100);
    recorder.advance(1000).unwrap();
    let (replay, _) = recorder.finish().unwrap();
    for (tick, runs) in [(730, 30), (700, 0), (699, 99), (50, 50)] {
        ticks.set(0);
        let fork = Fork::new(&replay, Counting::new(&ticks), tick).unwrap();
        assert_eq!(ticks.get(), runs, "{tick}");
        // However many runs start from it, only their own ticks are run.
        ticks.set(0);
        for height in [2.0, 3.0] {
            let mut run = fork.start(Counting::new(&ticks), PLAIN, 0).unwrap();
            run.input(height).unwrap();
            run.advance(5).unwrap();
            let (run, game) = run.finish().unwrap();
            assert_eq!(
                game.world.read::<Height>().get(game.ball).unwrap().0,
                height
            );
            assert_eq!((run.first(), run.last()), (tick, tick + 5));
        }
        assert_eq!(ticks.get(), 10);
    }
}

#[test]
fn a_game_without_readable_values_still_names_the_part() {
    let ticks = Rc::new(Cell::new(0));
    let (a, mut b) = (Counting::new(&ticks), Counting::new(&ticks));
    b.input(&2.0).unwrap();
    let found = differences(&a, &b).unwrap();
    assert_eq!(found.parts, ["test.height"]);
    assert!(found.values.is_empty());
    b.world.spawn();
    assert_eq!(differences(&a, &b).unwrap().parts, ["test.height", "world"]);
}

#[test]
fn compare_finds_the_first_tick_that_differs() {
    let (weak, strong) = (scene(5.0), scene(20.0));
    let (a, b) = (record(&weak, 30), record(&strong, 30));
    let shared = compare(&a, &b).unwrap();
    // The first execution is due half a second in, and the tick after it runs it.
    let expected = Shared {
        first: 0,
        last: 100,
        differs: Some(31),
    };
    assert_eq!(shared, expected);

    // A shorter run has fewer ticks to compare.
    let mut short = Recorder::new(fresh(&weak), header(&weak), 0);
    short.input(apply("GE_Burn", "walker")).unwrap();
    short.advance(20).unwrap();
    let (short, _) = short.finish().unwrap();
    let expected = Shared {
        first: 0,
        last: 20,
        differs: None,
    };
    assert_eq!(compare(&short, &b), Some(expected));

    // One tick in common is enough.
    let start = |tick| {
        let run = fork(&a, &weak, tick).start(fresh(&weak), header(&weak), 0);
        run.unwrap().finish().unwrap().0
    };
    let one = compare(&short, &start(20)).unwrap();
    assert_eq!((one.first, one.last, one.differs), (20, 20, None));
    assert_eq!(compare(&short, &start(21)), None);
}

#[test]
fn differences_name_the_values_of_both_states() {
    let (weak, strong) = (scene(5.0), scene(20.0));
    let a = seek(&record(&weak, 30), fresh(&weak), 31).unwrap();
    let b = seek(&record(&strong, 30), fresh(&strong), 31).unwrap();
    let found = differences(&a, &b).unwrap();
    assert_eq!(found.parts, ["ugas.controller"]);
    let shown: Vec<_> = found
        .values
        .iter()
        .map(|d| (d.place.to_string(), d.a.clone(), d.b.clone()))
        .collect();
    let number = |n| Some(Value::Number(n));
    assert_eq!(
        shown,
        [
            ("walker.Health".into(), number(95.0), number(80.0)),
            ("walker.Health.base".into(), number(95.0), number(80.0)),
        ]
    );
    assert_eq!(found.values[0].place, attribute("walker", "Health", false));
    let same = differences(&a, &a).unwrap();
    assert!(same.parts.is_empty() && same.values.is_empty());
}

fn attribute(entity: &str, name: &str, base: bool) -> Place {
    Place::Of {
        entity: entity.into(),
        what: Reading::Attribute {
            name: name.into(),
            base,
        },
    }
}

/// `Health`, `Health.base` and `effects`, with one effect that changes nothing.
fn similar(health: f64, health_base: f64, effects: f64) -> Scene {
    let text = r#"{
        "effects": [{"name": "GE_Armor", "duration": "infinite"}],
        "controllers": [{"name": "GC_Walker", "attributes": []}],
        "entities": [{"name": "walker", "controller": "GC_Walker"}]
    }"#;
    let mut scene: Scene = serde_json::from_str(text).unwrap();
    let attributes = [
        ("Health", health),
        ("Health.base", health_base),
        ("effects", effects),
    ];
    scene.controllers[0].attributes = attributes
        .map(|(name, base)| kepler_replay::ugas::Attribute {
            name: name.into(),
            base,
            min: None,
            max: None,
        })
        .into();
    scene
}

#[test]
fn no_name_hides_another_value() {
    let places = |a: &Ugas, b: &Ugas| -> Vec<Place> {
        let found = differences(a, b).unwrap().values;
        found.into_iter().map(|d| d.place).collect()
    };
    let game = fresh(&similar(1.0, 2.0, 3.0));
    for (other, name) in [
        (similar(9.0, 2.0, 3.0), "Health"),
        (similar(1.0, 9.0, 3.0), "Health.base"),
        (similar(1.0, 2.0, 9.0), "effects"),
    ] {
        let both = [false, true].map(|base| attribute("walker", name, base));
        assert_eq!(places(&game, &fresh(&other)), both);
    }

    let mut armed = fresh(&similar(1.0, 2.0, 3.0));
    armed.input(&apply("GE_Armor", "walker")).unwrap();
    let effects = Place::Of {
        entity: "walker".into(),
        what: Reading::Effects,
    };
    assert_eq!(places(&game, &armed), [effects]);
}

#[test]
fn two_places_never_look_the_same() {
    let effects = |entity: &str| Place::Of {
        entity: entity.into(),
        what: Reading::Effects,
    };
    for (place, text) in [
        (attribute("walker", "Health", true), "walker.Health.base"),
        (
            attribute("walker", "Health.base", false),
            "walker.\"Health.base\"",
        ),
        (
            attribute("walker.Health", "base", false),
            "\"walker.Health\".base",
        ),
        (
            attribute("walker", "\"Health\"", false),
            r#"walker."\"Health\"""#,
        ),
        (attribute("walker-1", "Max_HP", false), "walker-1.Max_HP"),
        (attribute("", "x", false), "\"\".x"),
        (attribute("walker", "effects", false), "walker.effects"),
        (effects("walker"), "walker (active effects)"),
        (
            Place::Of {
                entity: "walker.1".into(),
                what: Reading::Other("position"),
            },
            "\"walker.1\" (position)",
        ),
        (
            Place::Global("walker (active effects)".into()),
            "\"walker (active effects)\"",
        ),
        (Place::Global("walker.Health".into()), "\"walker.Health\""),
    ] {
        assert_eq!(place.to_string(), text);
    }
}

#[test]
fn an_effect_name_cannot_pass_for_a_level_or_two_effects() {
    let mut scene = similar(1.0, 2.0, 3.0);
    let plain = scene.effects[0].clone();
    for name in ["GE_Armor level 2", "GE_Armor, GE_Armor"] {
        let mut effect = plain.clone();
        effect.name = name.into();
        scene.effects.push(effect);
    }
    let shown = |inputs: &[(&str, u32)]| {
        let mut game = fresh(&scene);
        for (effect, level) in inputs {
            let input = Input::Apply {
                effect: (*effect).into(),
                to: "walker".into(),
                level: Some((*level).try_into().unwrap()),
            };
            game.input(&input).unwrap();
        }
        let found = differences(&fresh(&scene), &game).unwrap().values;
        assert_eq!(found.len(), 1);
        found[0].b.clone().unwrap().to_string()
    };
    assert_eq!(shown(&[("GE_Armor", 2)]), "GE_Armor level 2");
    assert_eq!(shown(&[("GE_Armor level 2", 1)]), "\"GE_Armor level 2\"");
    assert_eq!(shown(&[("GE_Armor", 1); 2]), "GE_Armor, GE_Armor");
    assert_eq!(
        shown(&[("GE_Armor, GE_Armor", 1)]),
        "\"GE_Armor, GE_Armor\""
    );
}

#[test]
fn observe_refuses_a_path_with_two_meanings() {
    let mut scene = similar(1.0, 2.0, 3.0);
    let unclear = |path: &str| Err(Wrong::Unclear(path.into()));
    let game = fresh(&scene);
    assert_eq!(game.observe("walker.Health"), Ok(1.0));
    assert_eq!(
        game.observe("walker.Health.base"),
        unclear("walker.Health.base")
    );
    assert_eq!(game.observe("walker.Health.base.base"), Ok(2.0));
    assert_eq!(game.observe("walker.effects.base"), Ok(3.0));
    let error = game.observe("walker.Health.base").unwrap_err().to_string();
    assert!(
        error.starts_with("`walker.Health.base` can mean two values"),
        "{error}"
    );

    // An entity `walker.Health` with an attribute `base`.
    let mut other = scene.controllers[0].clone();
    other.name = "GC_Other".into();
    other.attributes.truncate(1);
    other.attributes[0].name = "base".into();
    scene.controllers[0].attributes.truncate(1);
    scene.controllers.push(other);
    scene.entities.push(kepler_replay::ugas::Placement {
        name: "walker.Health".into(),
        controller: "GC_Other".into(),
    });
    let game = fresh(&scene);
    assert_eq!(game.observe("walker.Health"), Ok(1.0));
    assert_eq!(
        game.observe("walker.Health.base"),
        unclear("walker.Health.base")
    );
    assert_eq!(game.observe("walker.Health.base.base"), Ok(1.0));
    let missing = "walker.Health.Energy";
    assert_eq!(game.observe(missing), Err(Wrong::NoValue(missing.into())));
}

#[test]
fn values_show_effects_and_what_one_side_lacks() {
    let mut other = scene(5.0);
    other.entities.pop();
    let (mut a, b) = (fresh(&scene(5.0)), fresh(&other));
    for level in [None, Some(2)] {
        let input = Input::Apply {
            effect: "GE_Burn".into(),
            to: "walker".into(),
            level: level.map(|l: u32| l.try_into().unwrap()),
        };
        a.input(&input).unwrap();
    }
    for _ in 0..2 {
        a.input(&apply("GE_Vast", "walker")).unwrap();
    }
    let found = differences(&a, &b).unwrap();
    let at = |place: &str| {
        let mut values = found.values.iter();
        let found = values.find(|d| d.place.to_string() == place).unwrap();
        (found.a.clone(), found.b.clone())
    };
    let text = |text: &str| Some(Value::Text(text.into()));
    assert_eq!(
        at("walker (active effects)"),
        (
            text("GE_Burn until 3 s, GE_Burn level 2 until 3 s, GE_Vast, GE_Vast"),
            text("")
        )
    );
    assert_eq!(at("walker.Armor"), (text("inf"), Some(Value::Number(3.0))));
    assert_eq!(at("foe.Health"), (Some(Value::Number(100.0)), None));
    assert_eq!(Value::from(1.5).to_string(), "1.5");
    assert_eq!(at("foe (active effects)").0.unwrap().to_string(), "");
}

#[test]
fn a_stage_starts_the_same_scene_again_and_again() {
    let scene = scene(5.0);
    let stage = Stage::new(&scene).unwrap();
    let hash = |game: Ugas| game.world().hash().unwrap();
    assert_eq!(hash(stage.start(7).unwrap()), hash(fresh(&scene)));
    assert_eq!(hash(stage.start(7).unwrap()), hash(fresh(&scene)));
    assert_ne!(hash(stage.start(8).unwrap()), hash(fresh(&scene)));
}

#[test]
fn a_nan_on_the_way_names_its_tick() {
    let ticks = Rc::new(Cell::new(0));
    let game = || Counting::new(&ticks);
    let mut recorder = Recorder::new(game(), PLAIN, 0);
    recorder.advance(4).unwrap();
    let (good, _) = recorder.finish().unwrap();
    let mut bad = good.clone();
    bad.inputs.push(Timed {
        tick: 3,
        input: f64::NAN,
    });
    let error = seek(&bad, game(), 4).err().unwrap();
    assert!(matches!(error, Diverged::State { tick: 3, .. }), "{error}");

    let fork = Fork::new(&good, game(), 1).unwrap();
    let mut branch = fork.start(game(), PLAIN, 0).unwrap();
    let error = branch.follow(&bad).unwrap_err();
    assert!(matches!(error, Diverged::State { tick: 3, .. }), "{error}");

    // The state of tick 1 is good, but the run has no id: its bytes can't hold the NaN.
    let error = Fork::new(&bad, game(), 1).unwrap_err();
    assert!(matches!(error, Diverged::Unwritable(_)));
    assert!(
        error.to_string().starts_with("the run can't be written: "),
        "{error}"
    );
}

#[test]
fn an_entity_that_is_gone_has_no_values() {
    let scene = scene(5.0);
    let (a, mut b) = (fresh(&scene), fresh(&scene));
    let foe = b.entity("foe").unwrap();
    b.world_mut().despawn(foe);
    let found = differences(&a, &b).unwrap();
    assert_eq!(found.parts, ["ugas.controller", "world"]);
    assert_eq!(found.values.len(), 5);
    for value in found.values {
        assert!(matches!(&value.place, Place::Of { entity, .. } if entity == "foe"));
        assert!(value.a.is_some() && value.b.is_none());
    }
    assert_eq!(Place::Global("score".into()).to_string(), "score");
}

#[test]
fn each_way_to_go_wrong_has_its_error() {
    let ticks = Rc::new(Cell::new(0));
    let game = || Counting::new(&ticks);
    let record = |height: f64| {
        let mut recorder = Recorder::new(game(), PLAIN, 2);
        recorder.advance(1).unwrap();
        recorder.input(height).unwrap();
        recorder.advance(3).unwrap();
        recorder.finish().unwrap().0
    };
    let good = record(5.0);
    play(&good, game(), game).unwrap();
    let wrong = |change: &dyn Fn(&mut Replay<f64>)| {
        let mut replay = good.clone();
        change(&mut replay);
        play(&replay, game(), game).err().unwrap().to_string()
    };

    let refused = "tick 1: an input was refused: below the ground";
    assert_eq!(wrong(&|r| r.inputs[0].input = -1.0), refused);
    assert!(wrong(&|r| r.inputs[0].input = 6.0).starts_with("tick 1: the state hash is "));
    let of_other = record(6.0).snapshots[1].bytes.clone();
    assert!(
        wrong(&|r| r.snapshots[1].bytes = of_other.clone())
            .starts_with("tick 2: the snapshot has hash ")
    );
    assert_eq!(
        wrong(&|r| r.snapshots[1].tick = 3),
        "tick 3: the snapshot is one of tick 2"
    );
    assert!(
        wrong(&|r| r.snapshots[1].bytes.clear()).starts_with("tick 2: the snapshot doesn't load: ")
    );
    assert_eq!(
        wrong(&|r| r.hashes.truncate(4)),
        "tick 4: the snapshot comes after the last tick"
    );
    let unknown = play(&record(UNKNOWN), game(), game).err().unwrap();
    assert_eq!(
        unknown.to_string(),
        "tick 2: the snapshot doesn't fit: an unknown height"
    );

    let fork = Fork::new(&good, game(), 0).unwrap();
    for (height, why) in [
        (-1.0, refused),
        (
            BURSTS,
            "tick 1: system `burst` wrote a NaN or an infinity to `test.height`",
        ),
    ] {
        let mut other = good.clone();
        other.inputs[0].input = height;
        let mut branch = fork.start(game(), PLAIN, 0).unwrap();
        assert_eq!(branch.follow(&other).unwrap_err().to_string(), why);
    }
    // The same in a replay whose hash is right up to that tick.
    let mut bursts = good.clone();
    bursts.inputs[0].input = BURSTS;
    let mut high = game();
    high.tick().unwrap();
    high.input(&BURSTS).unwrap();
    bursts.hashes[1] = high.world().hash().unwrap();
    bursts.snapshots.clear();
    let error = seek(&bursts, game(), 2).err().unwrap();
    assert!(matches!(error, Diverged::State { tick: 1, .. }), "{error}");
    assert!(matches!(
        seek(&good, game(), 5),
        Err(Diverged::NoTick { tick: 5, .. })
    ));
}

/// Burns the walker at every tenth tick, so that inputs come at the ticks of the snapshots too. The
/// last tick is `ticks`.
fn record_kept(scene: &Scene, every: u64, keep: u64, ticks: u64) -> Replay<Input> {
    let mut recorder = Recorder::new(fresh(scene), header(scene), every).keep(keep);
    for tick in 0..ticks {
        if tick % 10 == 0 {
            recorder.input(apply("GE_Burn", "walker")).unwrap();
        }
        recorder.advance(1).unwrap();
    }
    recorder.finish().unwrap().0
}

#[test]
fn a_run_that_keeps_some_ticks_starts_at_the_newest_snapshot_that_is_old_enough() {
    let scene = scene(5.0);
    // The last tick less 35, down to a snapshot, which comes each 10 ticks. Tick 0 is no cut.
    for (ticks, first) in [
        (20, 0),
        (35, 0),
        (44, 0),
        (45, 10),
        (54, 10),
        (55, 20),
        (200, 160),
    ] {
        let whole = record_kept(&scene, 10, 0, ticks);
        assert_eq!(whole.origin, None);
        let kept = read(&record_kept(&scene, 10, 35, ticks));
        assert_eq!((kept.first(), kept.last()), (first, ticks), "{ticks} ticks");
        let index = usize::try_from(first).unwrap();
        assert_eq!(
            kept.hashes,
            whole.hashes[index..=usize::try_from(ticks).unwrap()]
        );
        let inputs: Vec<_> = whole
            .inputs
            .iter()
            .filter(|i| (first == 0 || i.tick > first) && i.tick < ticks)
            .cloned()
            .collect();
        assert_eq!(kept.inputs, inputs, "{ticks} ticks");
        assert!(kept.snapshots.iter().all(|s| s.tick > first || first == 0));
        assert_eq!(
            kept.origin.as_ref().map(|o| o.tick),
            (first > 0).then_some(first)
        );
        // The state of the cut, and not its inputs again, gives the hashes that the run had.
        let game = play(&kept, fresh(&scene), || fresh(&scene)).unwrap();
        assert_eq!(
            game.world().hash().unwrap(),
            whole.hashes[usize::try_from(ticks).unwrap()]
        );
    }
}

#[test]
fn a_run_that_goes_on_keeps_a_bounded_window() {
    let scene = scene(5.0);
    // From tick 960 to 1000: 35 ticks old, and 5 more since the snapshot.
    for ticks in [1000, 5000] {
        let kept = record_kept(&scene, 10, 35, ticks);
        assert_eq!(kept.first(), ticks - 40);
        assert_eq!(kept.hashes.len(), 41, "{ticks} ticks");
        assert_eq!(kept.snapshots.len(), 4, "{ticks} ticks");
        assert_eq!(kept.inputs.len(), 3, "{ticks} ticks");
        let origin = kept.origin.unwrap();
        assert_eq!(origin.header, header(&scene));
        assert_ne!(origin.run, 0);
    }
}

#[test]
fn a_run_without_a_limit_or_snapshots_keeps_every_tick() {
    let scene = scene(5.0);
    let whole = record_kept(&scene, 10, 0, 200);
    for kept in [
        record_kept(&scene, 0, 35, 200),
        record_kept(&scene, 10, 0, 200),
    ] {
        assert_eq!(kept.origin, None);
        assert_eq!(kept.hashes, whole.hashes);
        assert_eq!(kept.inputs, whole.inputs);
    }
}
