//! Rounds: who has no Health left goes down, and the body falls as a ragdoll.

use kepler_arena::{Arena, DOCUMENTS, Input, Refused, Setup};
use kepler_ecs::Entity;
use kepler_math::Vec3;
use kepler_replay::Game;
use kepler_ugas::TagId;
use std::sync::Arc;

#[path = "../examples/arena_digest.rs"]
#[allow(dead_code)] // Only its playtests.
mod arena_digest;
use arena_digest::{FIREBALL_DOWNS_GOBLIN, run};

/// The documents, with parts of them changed: the file, what was there, and what is there now.
fn changed(changes: &[(&str, &str, &str)]) -> Result<Arc<Setup>, Refused> {
    let mut texts = DOCUMENTS.map(|(name, text)| (name, text.to_owned()));
    for (file, from, to) in changes {
        let (_, text) = texts.iter_mut().find(|(name, _)| name == file).unwrap();
        assert!(text.contains(from), "{file} has no {from:?}");
        *text = text.replacen(from, to, 1);
    }
    let texts: Vec<_> = texts
        .iter()
        .map(|(name, text)| (*name, &text[..]))
        .collect();
    Setup::from_texts(&texts).map(Arc::new)
}

fn is_dead(arena: &Arena, name: &str) -> bool {
    arena.view(name).unwrap().tag_count(TagId::of("State.Dead")) > 0
}

/// What the tests look at of somebody.
struct Seen {
    entity: Entity,
    is_down: bool,
    position: Option<Vec3>,
}

fn actor(arena: &Arena, name: &str) -> Seen {
    let actor = arena.actors().find(|a| a.name == Some(name)).unwrap();
    Seen {
        entity: actor.entity,
        is_down: actor.is_down,
        position: actor.position,
    }
}

#[test]
fn a_goblin_without_health_goes_down_and_its_body_falls() {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let mut down_at = None;
    let mut lowest = f32::MAX;
    let mut seen = vec![];
    run(&setup, FIREBALL_DOWNS_GOBLIN, |label, arena| {
        let goblin = actor(arena, "goblin-1");
        let ragdoll = arena.ragdoll(goblin.entity);
        assert_eq!(goblin.is_down, !ragdoll.is_empty());
        assert_eq!(goblin.is_down, is_dead(arena, "goblin-1"));
        if goblin.is_down {
            assert_eq!(ragdoll.len(), 11);
            assert_eq!(goblin.position, Some(ragdoll[0].1.position));
            down_at.get_or_insert(arena.world().tick());
            // It lies where it stood, on the floor and not in it.
            for (_, at) in &ragdoll {
                let [x, y, z] = [at.position.x, at.position.y, at.position.z];
                assert!((x - 5.0).abs() < 2.0 && (z - 3.0).abs() < 2.0, "{at:?}");
                assert!(y > 0.0, "{at:?}");
            }
            lowest = lowest.min(ragdoll[0].1.position.y);
            assert!(arena.regions_of("goblin-1").is_empty());
        } else {
            assert_eq!(goblin.position.unwrap().y, 0.85);
        }
        if let Some(label) = label {
            let health = |name| arena.value(name, "Health").unwrap();
            seen.push((
                label.to_owned(),
                goblin.is_down,
                health("goblin-1"),
                health("goblin-2"),
            ));
        }
    });
    // The third hit lands half a second after the press at 12 s, at the end of a tick.
    assert_eq!(down_at, Some(12 * 60 + 30 + 1));
    // From standing, 0.94 m up, to lying.
    assert!(lowest < 0.3, "{lowest}");
    let expected = [
        ("start", false, 60.0, 100.0),
        ("first-hit", false, 35.0, 100.0),
        ("second-hit", false, 10.0, 100.0),
        ("down", true, 0.0, 100.0),
        // The next fireball finds the other goblin.
        ("next-goblin", true, 0.0, 75.0),
    ];
    let expected = expected.map(|(label, down, one, two)| (label.to_owned(), down, one, two));
    assert_eq!(seen, expected);
}

/// The documents, with a hero of 5 Health: the lava takes all of it at once.
fn weak_hero_texts() -> Vec<(&'static str, String)> {
    let mut texts = DOCUMENTS.map(|(name, text)| (name, text.to_owned()));
    let (_, scene) = texts
        .iter_mut()
        .find(|(name, _)| *name == "arena_scene.yaml")
        .unwrap();
    *scene = scene.replacen(
        "    team: Player\n",
        "    team: Player\n    attributeOverrides:\n      Health: 5\n",
        1,
    );
    texts.into()
}

fn weak_hero() -> Arena {
    let texts = weak_hero_texts();
    let texts: Vec<_> = texts
        .iter()
        .map(|(name, text)| (*name, &text[..]))
        .collect();
    Arena::new(&Arc::new(Setup::from_texts(&texts).unwrap()), 7)
}

fn ticks(arena: &mut Arena, ticks: u32) {
    (0..ticks).for_each(|_| arena.tick().unwrap());
}

/// Walks south into the lava until it goes down.
fn walk_into_lava(arena: &mut Arena) {
    arena.input(&Input::Move([0.0, -1.0])).unwrap();
    for _ in 0..120 {
        arena.tick().unwrap();
        if actor(arena, "player-1").is_down {
            return;
        }
    }
    panic!("the hero never went down");
}

#[test]
fn a_hero_who_is_down_neither_walks_nor_casts_nor_burns() {
    let mut arena = weak_hero();
    walk_into_lava(&mut arena);
    assert!(is_dead(&arena, "player-1"));
    assert_eq!(arena.value("player-1", "Health"), Some(0.0));
    let pelvis = |arena: &Arena| actor(arena, "player-1").position.unwrap();
    let fell = pelvis(&arena);
    ticks(&mut arena, 1);
    // No region holds it any more: it doesn't burn on.
    assert!(arena.regions_of("player-1").is_empty());
    let burning = arena.view("player-1").unwrap();
    assert_eq!(burning.tag_count(TagId::of("State.Debuff.Burning")), 0);
    drop(burning);
    // A press does nothing, nor does a walk: the ragdoll falls as it would without them.
    let mut still = weak_hero();
    walk_into_lava(&mut still);
    ticks(&mut still, 1);
    let mana = arena.value("player-1", "Mana");
    arena.input(&Input::Press("Fire".into())).unwrap();
    arena.input(&Input::Move([1.0, 0.0])).unwrap();
    ticks(&mut arena, 120);
    ticks(&mut still, 120);
    assert_eq!(arena.value("player-1", "Mana"), mana);
    assert_eq!(arena.value("goblin-1", "Health"), Some(60.0));
    let lies = pelvis(&arena);
    assert_eq!(lies, pelvis(&still));
    assert!(lies.y < fell.y, "{fell:?} {lies:?}");
    assert_eq!(arena.value("player-1", "Health"), Some(0.0));
}

#[test]
fn a_restore_while_the_body_falls_goes_on_the_same_way() {
    let mut arena = weak_hero();
    walk_into_lava(&mut arena);
    let snapshot = arena.world().save().unwrap();
    let hashes: Vec<u64> = (0..90)
        .map(|_| {
            arena.tick().unwrap();
            arena.world().hash().unwrap()
        })
        .collect();
    let mut other = weak_hero();
    other.world_mut().load(&snapshot).unwrap();
    assert!(actor(&other, "player-1").is_down);
    let again: Vec<u64> = (0..90)
        .map(|_| {
            other.tick().unwrap();
            other.world().hash().unwrap()
        })
        .collect();
    assert_eq!(again, hashes);
}

#[test]
fn without_a_death_effect_nobody_goes_down() {
    let weak = weak_hero_texts();
    let kept: Vec<_> = weak
        .iter()
        .filter(|(name, _)| *name != "rounds_dead_effect.yaml")
        .map(|(name, text)| (*name, &text[..]))
        .collect();
    let mut weak = Arena::new(&Arc::new(Setup::from_texts(&kept).unwrap()), 7);
    weak.input(&Input::Move([0.0, -1.0])).unwrap();
    ticks(&mut weak, 120);
    assert_eq!(weak.value("player-1", "Health"), Some(0.0));
    assert!(!actor(&weak, "player-1").is_down);
    assert!(weak.ragdoll(actor(&weak, "player-1").entity).is_empty());
}

#[test]
fn two_effects_that_grant_death_are_refused() {
    let Refused(problems) = changed(&[(
        "lava_burn_effect.yaml",
        "  - State.Debuff.Burning",
        "  - State.Dead",
    )])
    .unwrap_err();
    let messages: Vec<_> = problems.iter().map(|p| &p.message[..]).collect();
    assert_eq!(
        messages,
        [
            "arena applies the one effect that grants `State.Dead`, and DeadEffect, LavaBurnEffect do"
        ]
    );
}
