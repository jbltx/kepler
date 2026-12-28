//! What `Arena` tells whoever shows it.

use kepler_arena::{Actor, Arena, DOCUMENTS, Happened, Input, Setup};
use kepler_replay::Game;
use kepler_ugas::CueKind;
use std::sync::Arc;

/// The documents, with one part of a file changed.
fn start(file: &str, from: &str, to: &str) -> Arena {
    let texts = DOCUMENTS.map(|(name, text)| {
        assert!(
            name != file || text.contains(from),
            "{file} has no {from:?}"
        );
        let text = if name == file {
            text.replacen(from, to, 1)
        } else {
            text.to_owned()
        };
        (name, text)
    });
    let texts: Vec<_> = texts
        .iter()
        .map(|(name, text)| (*name, &text[..]))
        .collect();
    Arena::new(&Arc::new(Setup::from_texts(&texts).unwrap()), 7)
}

fn arena() -> Arena {
    start("", "", "")
}

fn fire(arena: &mut Arena) {
    arena.input(&Input::Press("Fire".into())).unwrap();
}

fn hero(arena: &Arena) -> Actor<'_> {
    arena.actors().next().unwrap()
}

/// What happened in each of the next ticks, with the number of the tick.
fn happened(arena: &mut Arena, ticks: u32) -> Vec<(u64, Happened)> {
    let mut all = vec![];
    for _ in 0..ticks {
        arena.tick().unwrap();
        let tick = arena.world().tick();
        all.extend(arena.happened().into_iter().map(|h| (tick, h)));
    }
    all
}

#[test]
fn a_cast_and_its_hit_are_told_once() {
    let mut arena = arena();
    assert_eq!(arena.happened(), []);
    fire(&mut arena);
    let [by, target] = ["player-1", "goblin-1"].map(|name| arena.entity(name).unwrap());
    let cast = Happened::Cast {
        by,
        seconds: 0.5,
        cooldown: Some(5.0),
    };
    let want = [(1, cast), (31, Happened::Hit { target })];
    assert_eq!(happened(&mut arena, 100), want);
    // Too early, so nothing starts.
    fire(&mut arena);
    assert_eq!(happened(&mut arena, 100), []);
}

#[test]
fn the_hit_of_a_fireball_has_its_cue() {
    let mut arena = arena();
    fire(&mut arena);
    let target = arena.entity("goblin-1").unwrap();
    let mut all = vec![];
    for _ in 0..100 {
        arena.tick().unwrap();
        let tick = arena.world().tick();
        all.extend(arena.cues().into_iter().map(|c| {
            (
                tick,
                c.target,
                c.tag.to_owned(),
                c.effect.to_owned(),
                c.kind,
            )
        }));
    }
    let want = (
        31,
        target,
        "GameplayCue.Character.Damage".to_owned(),
        "SimpleDamageEffect".to_owned(),
        CueKind::Execute,
    );
    assert_eq!(all, [want]);
}

/// The lava's own document has the cue, so whoever shows the arena needn't make one up.
#[test]
fn the_lava_has_its_cue_while_somebody_burns() {
    let mut arena = arena();
    let hero = arena.entity("player-1").unwrap();
    let mut kinds = vec![];
    let mut walk = |arena: &mut Arena, to: [f32; 2], ticks: u32| {
        arena.input(&Input::Move(to)).unwrap();
        for _ in 0..ticks {
            arena.tick().unwrap();
            for cue in arena.cues() {
                assert_eq!(
                    (cue.target, cue.tag, cue.effect),
                    (hero, "GameplayCue.Lava.Burn", "LavaBurnEffect")
                );
                kinds.push(cue.kind);
            }
        }
    };
    walk(&mut arena, [0.0, -1.0], 100);
    assert!(hero_burns(&arena));
    walk(&mut arena, [0.0, 1.0], 200);
    assert!(!hero_burns(&arena));
    let [first, .., last] = kinds[..] else {
        panic!("{kinds:?}")
    };
    assert_eq!((first, last), (CueKind::Add, CueKind::Remove));
    let burns = &kinds[1..kinds.len() - 1];
    assert!(burns.iter().all(|k| *k == CueKind::Execute), "{kinds:?}");
    assert!(!burns.is_empty(), "{kinds:?}");
}

fn hero_burns(arena: &Arena) -> bool {
    hero(arena).is_burning
}

#[test]
fn the_burn_of_a_region_is_no_hit() {
    let mut arena = arena();
    arena.input(&Input::Move([0.0, -1.0])).unwrap();
    assert_eq!(happened(&mut arena, 100), []);
    assert!(hero(&arena).is_burning);
}

#[test]
fn a_cooldown_without_a_fixed_length_has_none() {
    let mut arena = start(
        "fireball_cooldown_effect.yaml",
        "value: 5.0",
        "value: 0.1\n  curve: DamageByLevel",
    );
    fire(&mut arena);
    let all = happened(&mut arena, 1);
    assert!(
        matches!(all[..], [(1, Happened::Cast { cooldown: None, .. })]),
        "{all:?}"
    );
}

#[test]
fn an_actor_shows_what_it_can_do() {
    let mut arena = arena();
    let flags = |a: Actor| (a.is_casting, a.is_on_cooldown, a.can_pay, a.is_burning);
    assert_eq!(
        (hero(&arena).mana, hero(&arena).max_mana),
        (Some(100.0), Some(100.0))
    );
    assert_eq!(flags(hero(&arena)), (false, false, true, false));
    fire(&mut arena);
    arena.tick().unwrap();
    assert_eq!(hero(&arena).mana, Some(75.0));
    assert_eq!(flags(hero(&arena)), (true, true, true, false));
    happened(&mut arena, 40);
    assert_eq!(flags(hero(&arena)), (false, true, true, false));
    for _ in 0..3 {
        happened(&mut arena, 310);
        fire(&mut arena);
    }
    happened(&mut arena, 310);
    assert_eq!(hero(&arena).mana, Some(0.0));
    assert_eq!(flags(hero(&arena)), (false, false, false, false));

    let goblins: Vec<_> = arena.actors().skip(1).collect();
    assert!(hero(&arena).is_player && !goblins.iter().any(|a| a.is_player));
    for goblin in goblins {
        assert_eq!((goblin.mana, goblin.max_mana), (None, None));
        // The claw of `GoblinBehavior` costs nothing.
        assert_eq!(flags(goblin), (false, false, true, false));
    }
}

#[test]
fn the_most_mana_comes_from_the_documents() {
    let file = "spellcasting_attribute_set.yaml";
    assert_eq!(
        hero(&start(file, "max: 100", "max: 400")).max_mana,
        Some(400.0)
    );
    assert_eq!(hero(&start(file, "    max: 100\n", "")).max_mana, None);
}
