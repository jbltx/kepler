//! Rounds: who has no Health left goes down, and the body falls as a ragdoll.

use kepler_arena::{Arena, DOCUMENTS, Input, Outcome, Refused, Setup};
use kepler_ecs::Entity;
use kepler_math::Vec3;
use kepler_replay::Game;
use kepler_ugas::TagId;
use std::sync::Arc;

#[path = "../examples/arena_digest.rs"]
#[allow(dead_code)] // Only its playtests.
mod arena_digest;
use arena_digest::{FIREBALL_DOWNS_GOBLIN, HERO_RESPAWNS, ROUND_LOST, ROUND_WON, run};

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
    // From the spawn point too.
    for _ in 0..300 {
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

#[test]
fn the_hero_stands_up_again_at_the_spawn_point_with_a_new_life() {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let (mut down, mut stood) = (None, 0);
    let mut seen = vec![];
    run(&setup, HERO_RESPAWNS, |label, arena| {
        let hero = actor(arena, "player-1");
        let tick = arena.world().tick();
        match (hero.is_down, down) {
            (true, None) => down = Some(tick),
            (false, Some(since)) => {
                // Three seconds, as `RespawnSeconds` says.
                assert_eq!(tick - since, 180);
                let at = hero.position.unwrap() - Vec3::new(0.0, 0.85, -8.0);
                assert!(at.length() < 1e-3, "{at:?}");
                stood += 1;
                down = None;
            }
            _ => {}
        }
        if let Some(label) = label {
            let ragdoll = arena.ragdoll(hero.entity).len();
            let health = arena.value("player-1", "Health").unwrap();
            seen.push((label.to_owned(), hero.is_down, ragdoll, health));
        }
    });
    let expected = [
        ("start", false, 0, 100.0),
        ("in-lava", false, 0, 95.0),
        ("last-health", false, 0, 5.0),
        ("down", true, 11, 0.0),
        ("still-down", true, 11, 0.0),
        ("stands-up", false, 0, 100.0),
        ("casts-again", false, 0, 100.0),
    ];
    let expected =
        expected.map(|(label, down, parts, health)| (label.to_owned(), down, parts, health));
    assert_eq!(seen, expected);
}

#[test]
fn the_last_life_stays_down() {
    let mut arena = weak_hero();
    let entities = |arena: &Arena| arena.world().entity_count();
    let before = entities(&arena);
    walk_into_lava(&mut arena);
    ticks(&mut arena, 180);
    // The ragdoll is gone with all of its parts, and the hero walks again.
    assert!(!actor(&arena, "player-1").is_down);
    assert_eq!(entities(&arena), before);
    assert_eq!(arena.value("player-1", "Health"), Some(5.0));
    walk_into_lava(&mut arena);
    ticks(&mut arena, 600);
    assert!(actor(&arena, "player-1").is_down);
    assert!(is_dead(&arena, "player-1"));
}

#[test]
fn without_a_spawn_point_the_hero_stays_down() {
    let texts = weak_hero_texts();
    let texts: Vec<_> = texts
        .iter()
        .map(|(name, text)| {
            let text = if *name == "arena_scene.yaml" {
                text.replacen("      - Spawn.Player", "      - Rank.Runt", 1)
            } else {
                text.clone()
            };
            (*name, text)
        })
        .collect();
    let texts: Vec<_> = texts
        .iter()
        .map(|(name, text)| (*name, &text[..]))
        .collect();
    let mut arena = Arena::new(&Arc::new(Setup::from_texts(&texts).unwrap()), 7);
    walk_into_lava(&mut arena);
    ticks(&mut arena, 600);
    assert!(actor(&arena, "player-1").is_down);
}

#[test]
fn a_restore_before_the_hero_stands_up_goes_on_the_same_way() {
    let mut arena = weak_hero();
    walk_into_lava(&mut arena);
    ticks(&mut arena, 170);
    let snapshot = arena.world().save().unwrap();
    let hashes: Vec<u64> = (0..60)
        .map(|_| {
            arena.tick().unwrap();
            arena.world().hash().unwrap()
        })
        .collect();
    assert!(!actor(&arena, "player-1").is_down);
    let mut other = weak_hero();
    other.world_mut().load(&snapshot).unwrap();
    let again: Vec<u64> = (0..60)
        .map(|_| {
            other.tick().unwrap();
            other.world().hash().unwrap()
        })
        .collect();
    assert_eq!(again, hashes);
}

#[test]
fn rules_out_of_range_are_refused() {
    let rules = "rounds_rules.yaml";
    for (from, to, message) in [
        (
            "defaultBaseValue: 2.0",
            "defaultBaseValue: 0",
            "`Lives` of the controller Round is 0, not a whole number from 1 to 1000",
        ),
        (
            "defaultBaseValue: 2.0",
            "defaultBaseValue: 1.5",
            "`Lives` of the controller Round is 1.5, not a whole number from 1 to 1000",
        ),
        (
            "defaultBaseValue: 3.0",
            "defaultBaseValue: -1",
            "`RespawnSeconds` of the controller Round is -1, not a number from 0 to 3600",
        ),
    ] {
        let Refused(problems) = changed(&[(rules, from, to)]).unwrap_err();
        let messages: Vec<_> = problems.iter().map(|p| &p.message[..]).collect();
        assert_eq!(messages, [message]);
    }
}

fn has(arena: &Arena, tag: &str) -> bool {
    arena.view("player-1").unwrap().tag_count(TagId::of(tag)) > 0
}

/// The outcome at each label of a playtest, and whether the hero has the tags of both.
fn outcomes(script: &str) -> Vec<(String, Option<Outcome>, bool, bool)> {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let mut seen = vec![];
    let mut ended = None;
    run(&setup, script, |label, arena| {
        // Once over, it stays over.
        if ended.is_some() {
            assert_eq!(arena.outcome(), ended);
        }
        ended = arena.outcome();
        if let Some(label) = label {
            let tags = (has(arena, "Round.Won"), has(arena, "Round.Lost"));
            seen.push((label.to_owned(), arena.outcome(), tags.0, tags.1));
        }
    });
    seen
}

fn rows(rows: &[(&str, Option<Outcome>)]) -> Vec<(String, Option<Outcome>, bool, bool)> {
    let row = |(label, outcome): &(&str, Option<Outcome>)| {
        let won = *outcome == Some(Outcome::Won);
        let lost = *outcome == Some(Outcome::Lost);
        ((*label).to_owned(), *outcome, won, lost)
    };
    rows.iter().map(row).collect()
}

#[test]
fn the_round_is_won_when_both_goblins_are_down() {
    // Four fireballs aren't enough for both. The hero gets a new life in the lava, with new Mana.
    let expected = [
        ("start", None),
        ("one-down", None),
        ("out-of-mana", None),
        ("hero-down", None),
        ("new-life", None),
        ("won", Some(Outcome::Won)),
        ("still-won", Some(Outcome::Won)),
    ];
    assert_eq!(outcomes(ROUND_WON), rows(&expected));
}

#[test]
fn the_round_is_lost_when_the_hero_has_no_life_left() {
    let expected = [
        ("start", None),
        ("first-down", None),
        ("last-life", None),
        ("last-health", None),
        ("lost", Some(Outcome::Lost)),
        ("stays-down", Some(Outcome::Lost)),
    ];
    assert_eq!(outcomes(ROUND_LOST), rows(&expected));
}

#[test]
fn without_foes_the_round_is_never_won() {
    let setup = changed(&[
        ("arena_scene.yaml", "    team: Enemy\n", ""),
        ("arena_scene.yaml", "    team: Enemy\n", ""),
    ])
    .unwrap();
    let mut seen = None;
    run(&setup, FIREBALL_DOWNS_GOBLIN, |_, arena| {
        seen = Some(arena.outcome())
    });
    assert_eq!(seen, Some(None));
}

#[test]
fn without_its_effect_a_round_still_ends() {
    let weak = weak_hero_texts();
    let kept: Vec<_> = weak
        .iter()
        .filter(|(name, _)| *name != "rounds_outcome.yaml")
        .map(|(name, text)| (*name, &text[..]))
        .collect();
    let setup = Arc::new(Setup::from_texts(&kept).unwrap());
    let mut arena = Arena::new(&setup, 7);
    walk_into_lava(&mut arena);
    ticks(&mut arena, 180);
    walk_into_lava(&mut arena);
    assert_eq!(arena.outcome(), Some(Outcome::Lost));
}

#[test]
fn a_restart_starts_a_new_round_and_the_tick_goes_on() {
    let texts = weak_hero_texts();
    let texts: Vec<_> = texts.iter().map(|(n, t)| (*n, &t[..])).collect();
    let setup = Arc::new(Setup::from_texts(&texts).unwrap());
    let header = setup.header(7);
    let mut recorder = kepler_replay::Recorder::new(Arena::new(&setup, 7), header, 60);
    let lava = recorder.game().world().tick();
    recorder.input(Input::Move([0.0, -1.0])).unwrap();
    while !actor(recorder.game(), "player-1").is_down {
        recorder.advance(1).unwrap();
    }
    let to_go_down = recorder.tick() - lava;
    recorder.advance(180).unwrap();
    recorder.input(Input::Move([0.0, -1.0])).unwrap();
    while recorder.game().outcome().is_none() {
        recorder.advance(1).unwrap();
    }
    assert_eq!(recorder.game().outcome(), Some(Outcome::Lost));
    recorder.advance(10).unwrap();

    let tick = recorder.tick();
    recorder.input(Input::Restart).unwrap();
    let arena = recorder.game();
    assert_eq!(arena.world().tick(), tick);
    assert_eq!(arena.outcome(), None);
    assert!(!has(arena, "Round.Lost") && !has(arena, "State.Dead"));
    // Everybody stands where the scene puts them, as at tick 0.
    let fresh = Arena::new(&setup, 7);
    let stand = |arena: &Arena| {
        let actors = arena.actors();
        actors
            .map(|a| (a.position, a.health, a.mana, a.is_down))
            .collect::<Vec<_>>()
    };
    assert_eq!(stand(arena), stand(&fresh));
    // UGAS doesn't catch up on the ticks before: a fireball cast in the tick of the restart flies
    // as one cast at tick 0.
    let fireball = |arena: &mut Arena| {
        arena.input(&Input::Press("Fire".into())).unwrap();
        let mut health = vec![];
        for _ in 0..90 {
            arena.tick().unwrap();
            health.push((
                arena.value("goblin-1", "Health"),
                arena.value("player-1", "Mana"),
            ));
        }
        health
    };
    let mut first = Arena::new(&setup, 7);
    let mut later = Arena::new(&setup, 7);
    ticks(&mut later, 100);
    later.input(&Input::Restart).unwrap();
    let cast = fireball(&mut first);
    assert_ne!(cast[0], cast[89], "the fireball hit nobody");
    assert_eq!(fireball(&mut later), cast);
    recorder.input(Input::Move([0.0, -1.0])).unwrap();
    while !actor(recorder.game(), "player-1").is_down {
        recorder.advance(1).unwrap();
    }
    assert_eq!(recorder.tick() - tick, to_go_down);
    recorder.advance(30).unwrap();

    // The replay plays through the restart, and each snapshot after it loads.
    let (replay, arena) = recorder.finish().unwrap();
    assert!(replay.snapshots.iter().any(|s| s.tick > tick));
    let fresh = || Arena::new(&setup, 7);
    let played = kepler_replay::play(&replay, fresh(), fresh).unwrap();
    assert_eq!(
        played.world().hash().unwrap(),
        arena.world().hash().unwrap()
    );
}

#[test]
fn on_the_tick_it_falls_no_region_holds_the_hero() {
    let mut arena = weak_hero();
    walk_into_lava(&mut arena);
    assert!(arena.regions_of("player-1").is_empty());
    assert!(!has(&arena, "State.Debuff.Burning"));
}

/// A hero of 5 Health who starts in the lava, with these other changes.
fn in_lava(changes: &[(&str, &str, &str)]) -> Arena {
    let scene = "arena_scene.yaml";
    let hero = (
        scene,
        "    position: [0, 0, 0]\n    team: Player\n",
        "    position: [0, 0, 10]\n    team: Player\n    attributeOverrides:\n      Health: 5\n",
    );
    let changes: Vec<_> = [hero].into_iter().chain(changes.iter().copied()).collect();
    Arena::new(&changed(&changes).unwrap(), 7)
}

/// Ticks until the hero goes down, then until it stands again.
fn stand_up(arena: &mut Arena) {
    let mut fell = false;
    for _ in 0..600 {
        arena.tick().unwrap();
        let is_down = actor(arena, "player-1").is_down;
        fell |= is_down;
        if fell && !is_down {
            return;
        }
    }
    panic!("the hero never stood up again");
}

#[test]
fn a_hero_who_stands_up_where_it_fell_burns_again() {
    // Two burns for each life, a second apart. The new life stands up in the next tick.
    let scene = "arena_scene.yaml";
    let mut arena = in_lava(&[
        (scene, "      Health: 5\n", "      Health: 10\n"),
        (
            "rounds_rules.yaml",
            "defaultBaseValue: 3.0",
            "defaultBaseValue: 0",
        ),
        (scene, "position: [0, 0, -8]", "position: [0, 0, 10]"),
    ]);
    stand_up(&mut arena);
    // In the tick it stands up, the new life enters the lava and burns.
    assert_eq!(arena.regions_of("player-1"), ["LavaPit"]);
    assert!(
        has(&arena, "State.Debuff.Burning"),
        "the new life doesn't burn"
    );
    assert_eq!(arena.value("player-1", "Health"), Some(5.0));
    ticks(&mut arena, 60);
    assert_eq!(arena.outcome(), Some(Outcome::Lost));
}

#[test]
fn a_round_won_while_the_hero_is_down_stays_won() {
    let scene = "arena_scene.yaml";
    let mut arena = in_lava(&[
        (scene, "position: [5, 0, 3]", "position: [1, 0, 10]"),
        (scene, "      Health: 60\n", "      Health: 10\n"),
        (
            scene,
            "    position: [-4, 0, 6]\n",
            "    position: [-1, 0, 10]\n    attributeOverrides:\n      Health: 10\n",
        ),
    ]);
    // The hero falls first, then a second later both goblins do.
    ticks(&mut arena, 2);
    assert!(actor(&arena, "player-1").is_down);
    assert_eq!(arena.outcome(), None);
    ticks(&mut arena, 70);
    assert_eq!(arena.outcome(), Some(Outcome::Won));
    assert!(has(&arena, "Round.Won"));
    // Past the three seconds of the respawn: it would stand up without the tag.
    ticks(&mut arena, 240);
    assert_eq!(arena.outcome(), Some(Outcome::Won));
    assert!(
        has(&arena, "Round.Won"),
        "the outcome says won, the hero doesn't"
    );
    assert!(actor(&arena, "player-1").is_down);
}
