//! The three playtests of UGAS's arena, with what UGAS's own runtime expects of them.

use kepler_arena::{Arena, DOCUMENTS, Setup, WALK_SPEED};
use kepler_content::{Format, Value, check, load};
use kepler_math::Vec3;
use kepler_ugas::TagId;
use std::sync::Arc;

#[path = "../examples/arena_digest.rs"]
mod arena_digest;
use arena_digest::{
    CAST_FIREBALL, GOBLIN_HITS_YOU, GOBLIN_SEES_YOU, MOVE_RIGHT, Step, WALK_INTO_LAVA,
    arena_digest, run, steps,
};

/// What `look` finds at each `observe`.
fn observe<T>(script: &str, look: impl Fn(&Arena) -> T) -> Vec<(String, T)> {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let mut seen = vec![];
    run(&setup, script, |label, arena| {
        if let Some(label) = label {
            seen.push((label.to_owned(), look(arena)));
        }
    });
    seen
}

fn has(arena: &Arena, name: &str, tag: &str) -> bool {
    arena.view(name).unwrap().tag_count(TagId::of(tag)) > 0
}

fn position(arena: &Arena, name: &str) -> Vec3 {
    let mut actors = arena.actors();
    let actor = actors.find(|a| a.name == Some(name));
    actor.unwrap().position.unwrap()
}

#[test]
fn move_right() {
    let seen = observe(MOVE_RIGHT, |arena| {
        ["player-1", "goblin-1", "goblin-2"].map(|name| position(arena, name))
    });
    let [(start, before), (end, after)] = &seen[..] else {
        panic!("{seen:?}");
    };
    assert_eq!([&start[..], end], ["start", "after-move"]);
    let way = after[0] - before[0];
    // A second, on the floor.
    assert!(
        (way.x - WALK_SPEED).abs() < 1e-3 && way.z.abs() < 1e-3,
        "{way:?}"
    );
    for (before, after) in before.iter().zip(after) {
        // Jolt keeps a character a little above the floor.
        assert!((after.y - before.y).abs() < 0.03, "{before:?} {after:?}");
    }
    // The goblins stay where the scene puts them.
    for i in [1, 2] {
        let way = after[i] - before[i];
        assert!(way.x.abs() < 1e-3 && way.z.abs() < 1e-3, "{way:?}");
    }
}

/// The value at a place in the long form of the document with this name.
fn value(document: &str, pointer: &str) -> Value {
    let reports = DOCUMENTS
        .iter()
        .map(|(name, text)| check(name, text, Format::of(name).unwrap()));
    let game = load(reports.collect()).game.unwrap();
    let mut documents = game.documents.iter();
    let document = documents.find(|d| d.name() == Some(document)).unwrap();
    let steps = pointer.split('/').skip(1);
    let found = steps.fold(&document.value, |value, step| match value {
        Value::List(items) => &items[step.parse::<usize>().unwrap()],
        value => value.as_map().and_then(|map| map.get(step)).unwrap(),
    });
    found.clone()
}

fn number(document: &str, pointer: &str) -> f64 {
    value(document, pointer).as_number().unwrap()
}

#[test]
fn cast_fireball() {
    let seen = observe(CAST_FIREBALL, |arena| {
        (
            arena.value("player-1", "Mana").unwrap(),
            ["player-1", "goblin-1", "goblin-2"].map(|name| arena.value(name, "Health").unwrap()),
            has(arena, "player-1", "Cooldown.Ability.Fireball"),
            has(arena, "player-1", "State.Casting"),
        )
    });
    let (_, (mana, [player, near, far], ..)) = seen[0];
    let paid = (mana + number("ManaCostEffect_25", "/modifiers/0/magnitude/value")).max(0.0);
    // The hero casts it at the level of the first point.
    let level = number("PlayerCharacter", "/abilities/0/level");
    assert_eq!(number("DamageByLevel", "/points/0/in"), level);
    let factor = number("SimpleDamageEffect", "/modifiers/0/magnitude/value");
    let hit = (near + factor * number("DamageByLevel", "/points/0/out")).max(0.0);
    assert!(paid < mana && hit < near, "{paid} {hit}");
    let expected = [
        ("start", (mana, [player, near, far], false, false)),
        ("casting", (paid, [player, near, far], true, true)),
        ("hit", (paid, [player, hit, far], true, false)),
        ("during-cooldown", (paid, [player, hit, far], true, false)),
        ("after-cooldown", (paid, [player, hit, far], false, false)),
    ];
    assert_eq!(seen, expected.map(|(label, row)| (label.to_owned(), row)));
}

#[test]
fn walk_into_lava() {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let burn = number("LavaBurnEffect", "/modifiers/0/magnitude/value");
    let period = number("LavaBurnEffect", "/period/period");
    let mut most = None;
    // How long the hero has been in the lava, in ticks.
    let mut ticks = 0;
    let mut seen = vec![];
    run(&setup, WALK_INTO_LAVA, |label, arena| {
        let regions = arena.regions_of("player-1");
        let is_inside = !regions.is_empty();
        let Some(label) = label else {
            ticks += u32::from(is_inside);
            return;
        };
        let health = arena.value("player-1", "Health").unwrap();
        // It burns on the way in, and then after each period.
        let burns = if ticks > 0 {
            1.0 + (f64::from(ticks - 1) / 60.0 / period).floor()
        } else {
            0.0
        };
        let most = *most.get_or_insert(health);
        assert_eq!(health, (most + burns * burn).max(0.0), "{label}");
        assert_eq!(regions, if is_inside { vec!["LavaPit"] } else { vec![] });
        for tag in ["State.Debuff.Burning", "Zone.Hazard.Fire"] {
            assert_eq!(has(arena, "player-1", tag), is_inside, "{label}: {tag}");
        }
        seen.push((label.to_owned(), is_inside, burns > 0.0));
    });
    let expected = [
        ("start", false, false),
        ("before-lava", false, false),
        ("entered", true, true),
        ("inside", true, true),
        ("walked-out", false, true),
        ("later", false, true),
    ];
    assert_eq!(
        seen,
        expected.map(|(label, inside, burnt)| (label.to_owned(), inside, burnt))
    );
}

#[test]
fn a_goblin_sees_who_stands_in_front_of_it() {
    let seen = observe(GOBLIN_SEES_YOU, |arena| {
        let sees = |name| (arena.aware_of(name), has(arena, name, "State.Perceiving"));
        (sees("goblin-1"), sees("goblin-2"))
    });
    let nobody = || (vec![], false);
    let player = (vec!["player-1".to_owned()], true);
    let expected = [
        ("start", nobody(), nobody()),
        ("beside", nobody(), nobody()),
        ("in-front", nobody(), player.clone()),
        ("reached", nobody(), player),
        ("gone", nobody(), nobody()),
    ];
    let expected = expected.map(|(label, one, two)| (label.to_owned(), (one, two)));
    assert_eq!(seen, expected);
}

/// Along the ground.
fn apart(arena: &Arena, one: &str, other: &str) -> f32 {
    let way = position(arena, one) - position(arena, other);
    kepler_math::f32::sqrt(way.x * way.x + way.z * way.z)
}

#[test]
fn a_goblin_chases_whom_it_sees_until_it_is_out_of_sight() {
    let start = observe(GOBLIN_SEES_YOU, |arena| position(arena, "goblin-2"))[0].1;
    let seen = observe(GOBLIN_SEES_YOU, |arena| {
        (
            position(arena, "goblin-2"),
            apart(arena, "goblin-2", "player-1"),
        )
    });
    let at = |label: &str| seen.iter().find(|(l, _)| l == label).unwrap().1;
    let stood = at("beside").0 - start;
    assert!(
        stood.x.abs() < 1e-3 && stood.z.abs() < 1e-3,
        "it stood until it saw: {stood:?}"
    );
    let reach = number("GoblinBehaviorSet", "/attributes/3/defaultBaseValue");
    let (_, near) = at("reached");
    assert!(
        (f64::from(near) - reach).abs() < 0.1,
        "it stops at its reach: {near}"
    );
    let (gone, far) = at("gone");
    assert!(far > 6.0, "{far}");
    assert!(
        (gone - start).length() > 3.0,
        "it walked {:?}",
        gone - start
    );
}

#[test]
fn a_goblin_claws_whom_it_reaches() {
    let claw = number("GoblinClawDamage", "/modifiers/0/magnitude/value");
    let seen = observe(GOBLIN_HITS_YOU, |arena| {
        let health = arena.value("player-1", "Health").unwrap();
        (health, has(arena, "goblin-1", "Cooldown.Ability.Claw"))
    });
    let hits = |n: f64| 100.0 + n * claw;
    let expected = [
        ("start", (100.0, false)),
        ("seen", (100.0, false)),
        ("first-hit", (hits(1.0), true)),
        ("second-hit", (hits(2.0), true)),
        ("ran-away", (hits(2.0), false)),
        ("safe", (hits(2.0), false)),
    ];
    assert_eq!(seen, expected.map(|(label, row)| (label.to_owned(), row)));
}

#[test]
fn the_goblins_of_the_ugas_playtests_see_nobody() {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    for script in [MOVE_RIGHT, CAST_FIREBALL, WALK_INTO_LAVA] {
        run(&setup, script, |label, arena| {
            for goblin in ["goblin-1", "goblin-2"] {
                assert_eq!(arena.aware_of(goblin), [] as [String; 0], "{label:?}");
                assert!(!has(arena, goblin, "State.Perceiving"));
            }
        });
    }
}

#[test]
fn a_walk_in_short_steps_ends_at_the_same_tick() {
    let setup = Setup::from_texts(&DOCUMENTS).unwrap();
    let short = [r#"{ "advance": 0.01 }"#; 100].join(", ");
    let split = MOVE_RIGHT.replace(r#"{ "advance": 1.0 }"#, &short);
    assert_ne!(split, MOVE_RIGHT);
    let ticks = |script| {
        let steps = steps(&setup, script).unwrap().into_iter();
        steps
            .map(|step| if let Step::Ticks(n) = step { n } else { 0 })
            .sum::<u64>()
    };
    assert_eq!([ticks(MOVE_RIGHT), ticks(&split)], [60, 60]);
}

#[test]
fn a_script_that_isnt_a_playtest_is_an_error() {
    let setup = Setup::from_texts(&DOCUMENTS).unwrap();
    let error = |script: &str| steps(&setup, script).err().unwrap();
    assert!(error("not json").starts_with("the script: "));
    assert_eq!(error("{}"), "the script has no array of steps");
    let wrong = [
        (
            r#"{ "set": { "Key.D": "on" } }"#,
            r#"Key.D is set to "on", not a number"#,
        ),
        (r#"{ "advance": -1.0 }"#, "can't advance -1 seconds"),
        (
            r#"{ "wait": 1 }"#,
            r#"a step that sets, advances or observes nothing: {"wait":1}"#,
        ),
    ];
    for (step, why) in wrong {
        assert_eq!(error(&format!(r#"{{ "steps": [{step}] }}"#)), why);
    }
}

/// `examples/arena_digest.rs` says how to compare this with wasm.
#[test]
fn the_digest_of_all_playtests_is_the_same_twice() {
    let digest = arena_digest();
    println!("{digest:x}");
    assert_eq!(arena_digest(), digest);
}
