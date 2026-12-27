//! The three playtests of UGAS's arena, with what UGAS's own runtime expects of them.

use kepler_arena::{Arena, DOCUMENTS, Setup};
use kepler_math::Vec3;
use kepler_ugas::TagId;
use std::sync::Arc;

#[path = "../examples/arena_digest.rs"]
mod arena_digest;
use arena_digest::{CAST_FIREBALL, MOVE_RIGHT, Step, WALK_INTO_LAVA, arena_digest, run, steps};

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
    // 5 m/s for a second, on the floor.
    assert!((way.x - 5.0).abs() < 1e-3 && way.z.abs() < 1e-3, "{way:?}");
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
    let expected = [
        ("start", (100.0, [100.0, 60.0, 100.0], false, false)),
        ("casting", (75.0, [100.0, 60.0, 100.0], true, true)),
        ("hit", (75.0, [100.0, 35.0, 100.0], true, false)),
        ("during-cooldown", (75.0, [100.0, 35.0, 100.0], true, false)),
        ("after-cooldown", (75.0, [100.0, 35.0, 100.0], false, false)),
    ];
    assert_eq!(seen, expected.map(|(label, row)| (label.to_owned(), row)));
}

#[test]
fn walk_into_lava() {
    let seen = observe(WALK_INTO_LAVA, |arena| {
        (
            arena.value("player-1", "Health").unwrap(),
            arena.regions_of("player-1").join(" "),
            has(arena, "player-1", "State.Debuff.Burning"),
            has(arena, "player-1", "Zone.Hazard.Fire"),
        )
    });
    let row = |label: &str, health, inside| {
        let regions = if inside { "LavaPit" } else { "" };
        (
            label.to_owned(),
            (health, regions.to_owned(), inside, inside),
        )
    };
    assert_eq!(
        seen,
        [
            row("start", 100.0, false),
            row("before-lava", 100.0, false),
            row("entered", 95.0, true),
            row("inside", 80.0, true),
            row("walked-out", 80.0, false),
            row("later", 80.0, false),
        ]
    );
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
