//! What goblins do by themselves, beyond the playtests: other numbers, the dead, and saves.

use kepler_arena::{Arena, DOCUMENTS, Decision, Input, Refused, Setup};
use kepler_replay::Game;
use kepler_ugas::{EffectId, EffectSpec, TagId};
use std::sync::Arc;

#[path = "../examples/arena_digest.rs"]
mod arena_digest;
use arena_digest::{GOBLIN_HITS_YOU, GOBLIN_SEES_YOU, run};

const BEHAVIOR: &str = "goblin_behavior.yaml";
const SCENE: &str = "arena_scene.yaml";

/// The documents, with parts of them changed: the file, what was there, and what is there now.
fn changed(changes: &[(&str, &str, &str)]) -> Result<Arc<Setup>, Refused> {
    let mut texts = DOCUMENTS.map(|(name, text)| (name, text.to_owned()));
    for (file, from, to) in changes {
        let (_, text) = texts.iter_mut().find(|(name, _)| name == file).unwrap();
        assert!(text.contains(from), "{file} has no {from:?}");
        *text = text.replacen(from, to, 1);
    }
    let texts: Vec<_> = texts.iter().map(|(n, t)| (*n, &t[..])).collect();
    Setup::from_texts(&texts).map(Arc::new)
}

/// Whom each goblin was aware of at each `observe` of the playtest.
fn seen(setup: &Arc<Setup>) -> Vec<(String, [Vec<String>; 2])> {
    let mut seen = vec![];
    run(setup, GOBLIN_SEES_YOU, |label, arena| {
        if let Some(label) = label {
            let aware = ["goblin-1", "goblin-2"].map(|name| arena.aware_of(name));
            seen.push((label.to_owned(), aware));
        }
    });
    seen
}

fn nobody_ever(setup: &Arc<Setup>) -> bool {
    seen(setup)
        .iter()
        .all(|(_, [one, two])| one.is_empty() && two.is_empty())
}

#[test]
fn numbers_that_make_no_sense_are_refused() {
    for (from, to, name) in [
        ("45.0", "180.5", "SightHalfAngle"),
        ("45.0", "-1", "SightHalfAngle"),
        ("6.0", "-0.5", "SightRange"),
        ("6.0", "1000.5", "SightRange"),
        ("3.0", "100.5", "ChaseSpeed"),
        ("1.5", "-0.1", "Reach"),
    ] {
        let from = format!("defaultBaseValue: {from}");
        let to = format!("defaultBaseValue: {to}");
        let Refused(problems) = changed(&[(BEHAVIOR, &from, &to)]).unwrap_err();
        let said = problems
            .iter()
            .map(|p| p.message.clone())
            .collect::<Vec<_>>();
        let want = format!("`{name}` of the controller GoblinBehavior is");
        assert!(said.len() == 1 && said[0].starts_with(&want), "{said:?}");
    }
    let edges = [
        ("6.0", "1000"),
        ("6.0", "0"),
        ("45.0", "180"),
        ("45.0", "0"),
    ];
    for (from, to) in edges {
        let from = format!("defaultBaseValue: {from}");
        let to = format!("defaultBaseValue: {to}");
        assert!(changed(&[(BEHAVIOR, &from, &to)]).is_ok(), "{to}");
    }
}

#[test]
fn arena_applies_one_effect_for_awareness() {
    let two = (
        "goblin_perceiving.yaml",
        "  displayName: Perceiving\n  description: Sees a hostile controller\n",
        "  displayName: Perceiving\n  description: Sees a hostile controller\n---\n$schema: https://ugas.jbltx.com/v1.0.0-draft.37/schemas/gameplay_effect.json\nname: Other\ndurationPolicy: Infinite\ngrantedTags: [State.Perceiving]\n",
    );
    let Refused(problems) = changed(&[two]).unwrap_err();
    let said: Vec<_> = problems.iter().map(|p| &p.message[..]).collect();
    assert_eq!(
        said,
        [
            "arena applies the one effect that grants `State.Perceiving`, and Other, PerceivingEffect do"
        ]
    );
}

#[test]
fn without_a_behavior_or_the_effect_nobody_becomes_aware() {
    assert!(
        !nobody_ever(&changed(&[]).unwrap()),
        "the playtest has somebody"
    );
    let renamed = (BEHAVIOR, "name: GoblinBehavior\n", "name: OgreBehavior\n");
    assert!(nobody_ever(&changed(&[renamed]).unwrap()));
    let no_range = (BEHAVIOR, "name: SightRange", "name: SightRangeLater");
    assert!(nobody_ever(&changed(&[no_range]).unwrap()));
    let no_effect = (
        "goblin_perceiving.yaml",
        "  - State.Perceiving\nmetadata",
        "  - State.Combat\nmetadata",
    );
    assert!(nobody_ever(&changed(&[no_effect]).unwrap()));
}

#[test]
fn the_dead_see_nobody_and_nobody_sees_them() {
    let dead = |placement: &str| {
        let with = format!("{placement}\n    startupTags: [State.Dead]");
        changed(&[(SCENE, placement, &with)]).unwrap()
    };
    assert!(nobody_ever(&dead("instanceId: goblin-2")));
    assert!(nobody_ever(&dead("instanceId: player-1")));
}

/// Goblins that see all around, so that goblin-1 sees the player from the start.
const AROUND: (&str, &str, &str) = (BEHAVIOR, "defaultBaseValue: 45.0", "defaultBaseValue: 180");

#[test]
fn who_sees_all_around_sees_the_player_from_the_start() {
    let setup = changed(&[AROUND]).unwrap();
    let mut arena = Arena::new(&setup, 7);
    for _ in 0..5 {
        arena.tick().unwrap();
    }
    // goblin-1 is 5.8 m away, goblin-2 7.2 m.
    assert_eq!(arena.aware_of("goblin-1"), ["player-1"]);
    assert_eq!(arena.aware_of("goblin-2"), [] as [&str; 0]);
    let perceiving = arena
        .view("goblin-1")
        .unwrap()
        .tag_count(TagId::of("State.Perceiving"));
    assert_eq!(perceiving, 1);
    let document = arena.save_document("goblin-1").unwrap();
    assert_eq!(document.active_effects.len(), 0, "awareness isn't saved");
    assert!(arena.aware_of("nobody").is_empty());
}

/// goblin-1 with a rotation about Y in its placement.
fn turned(rotation: &str) -> Result<Arc<Setup>, Refused> {
    let to = format!("    instanceId: goblin-1\n    rotation: {rotation}\n");
    changed(&[(SCENE, "    instanceId: goblin-1\n", &to)])
}

/// Whom each goblin saw after its first look.
fn first_look(setup: &Arc<Setup>) -> [Vec<String>; 2] {
    let mut arena = Arena::new(setup, 7);
    for _ in 0..5 {
        kepler_replay::Game::tick(&mut arena).unwrap();
    }
    ["goblin-1", "goblin-2"].map(|name| arena.aware_of(name))
}

#[test]
fn a_goblin_looks_where_its_placement_turns_it() {
    let none: Vec<String> = vec![];
    let ahead = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    assert_eq!(first_look(&ahead), [none.clone(), none.clone()]);
    // About 136 degrees about Y, of length 1.08: from +Z towards the hero, 5.8 m away.
    let setup = turned("[0, -1, 0, 0.4]").unwrap();
    let facing = Arena::new(&setup, 7).sight("goblin-1").unwrap().facing;
    assert_eq!(facing, [-0.8, 0.0, 0.4 * 0.4 - 1.0]);
    let sight = Arena::new(&setup, 7).sight("goblin-2").unwrap().facing;
    assert_eq!(sight, [0.0, 0.0, 1.0]);
    assert_eq!(first_look(&setup), [vec!["player-1".to_owned()], none]);
}

#[test]
fn a_goblin_that_faces_up_or_down_is_refused() {
    for rotation in ["[0.7071, 0, 0, 0.7071]", "[0, 0, 0, 0]"] {
        let Refused(problems) = turned(rotation).unwrap_err();
        let said: Vec<_> = problems
            .iter()
            .map(|p| (&p.path[..], &p.message[..]))
            .collect();
        assert_eq!(
            said,
            [(
                "/placements/1/rotation",
                "arena turns a placement along the ground, and this rotation faces straight up or \
                 down"
            )],
            "{rotation}"
        );
    }
}

/// Where goblin-2 is at each `observe` of the playtest, along the ground.
fn walked(setup: &Arc<Setup>) -> Vec<[f32; 2]> {
    let mut at = vec![];
    run(setup, GOBLIN_SEES_YOU, |label, arena| {
        if label.is_some() {
            let goblin = arena.actors().find(|a| a.name == Some("goblin-2")).unwrap();
            let p = goblin.position.unwrap();
            at.push([p.x, p.z]);
        }
    });
    at
}

#[test]
fn a_goblin_without_a_chase_speed_stays_and_a_faster_one_gets_further() {
    let moved = |at: &[[f32; 2]]| {
        let [x, z] = [0, 1].map(|i| at[at.len() - 1][i] - at[0][i]);
        kepler_math::f32::sqrt(x * x + z * z)
    };
    let usual = moved(&walked(&changed(&[]).unwrap()));
    let stays = (BEHAVIOR, "name: ChaseSpeed", "name: ChaseSpeedLater");
    assert!(moved(&walked(&changed(&[stays]).unwrap())) < 1e-3);
    let faster = (BEHAVIOR, "defaultBaseValue: 3.0", "defaultBaseValue: 4.5");
    let further = moved(&walked(&changed(&[faster]).unwrap()));
    assert!(usual > 3.0 && further > usual + 1.0, "{usual} {further}");
}

/// The hero's Health at the end of the playtest where a goblin hits.
fn health_after_hits(setup: &Arc<Setup>) -> f64 {
    let mut health = None;
    run(setup, GOBLIN_HITS_YOU, |_, arena| {
        health = arena.value("player-1", "Health");
    });
    health.unwrap()
}

#[test]
fn a_claw_needs_its_target_near_when_it_lands() {
    assert_eq!(health_after_hits(&changed(&[]).unwrap()), 80.0);
    let short = ("goblin_claw.yaml", "maxRange: 2.0", "maxRange: 1.0");
    assert_eq!(
        health_after_hits(&changed(&[short]).unwrap()),
        100.0,
        "it stops at 1.5 m"
    );
    let unarmed = (
        BEHAVIOR,
        "abilities:\n  - abilityClass: GoblinClawAbility  # arena grants it to each Goblin, and uses it within Reach\n    level: 1\n",
        "",
    );
    assert_eq!(health_after_hits(&changed(&[unarmed]).unwrap()), 100.0);
    let slow = ("goblin_claw.yaml", "  value: 1.9", "  value: 60");
    assert_eq!(
        health_after_hits(&changed(&[slow]).unwrap()),
        90.0,
        "one hit a minute"
    );
}

/// Where somebody stands, along the ground.
fn ground(arena: &Arena, name: &str) -> [f32; 2] {
    let actor = arena.actors().find(|a| a.name == Some(name)).unwrap();
    let p = actor.position.unwrap();
    [p.x, p.z]
}

fn apart(arena: &Arena, one: &str, other: &str) -> f32 {
    let ([x, z], [a, b]) = (ground(arena, one), ground(arena, other));
    kepler_math::f32::sqrt((x - a) * (x - a) + (z - b) * (z - b))
}

#[test]
fn a_fast_goblin_stops_at_its_reach() {
    // 1.7 m in a tick, more than is left to 1.5 m.
    let fast = (BEHAVIOR, "defaultBaseValue: 3.0", "defaultBaseValue: 100");
    let setup = changed(&[AROUND, fast]).unwrap();
    let mut arena = Arena::new(&setup, 7);
    let mut nearest = f32::MAX;
    for _ in 0..120 {
        arena.tick().unwrap();
        nearest = nearest.min(apart(&arena, "goblin-1", "player-1"));
    }
    assert!((1.48..1.5).contains(&nearest), "{nearest}");
    assert!(
        arena.value("player-1", "Health").unwrap() < 100.0,
        "it claws"
    );
}

#[test]
fn a_goblin_doesnt_chase_who_died_since_it_looked() {
    let setup = changed(&[AROUND]).unwrap();
    let by_itself = Arena::new(&setup, 7);
    let mut driven = Arena::new(&setup, 7);
    for _ in 0..10 {
        driven.tick().unwrap();
    }
    let chase = Input::Decide {
        character: "goblin-1".into(),
        decision: Decision::Chase("player-1".into()),
    };
    driven.input(&chase).unwrap();
    for mut arena in [by_itself, driven] {
        stays_when_its_target_dies(&mut arena);
    }
}

fn stays_when_its_target_dies(arena: &mut Arena) {
    for _ in 0..10 {
        arena.tick().unwrap();
    }
    let player = arena.entity("player-1").unwrap();
    let before = ground(arena, "goblin-1");
    arena.tick().unwrap();
    assert_ne!(ground(arena, "goblin-1"), before, "it chases");
    // Not by its Health, so the body stays where it is.
    let dead = EffectSpec::new(EffectId::of("DeadEffect"));
    kepler_ugas::apply(arena.world_mut(), player, dead).unwrap();
    assert_eq!(arena.aware_of("goblin-1"), ["player-1"]);
    let before = ground(arena, "goblin-1");
    arena.tick().unwrap();
    assert_eq!(ground(arena, "goblin-1"), before);
}

#[test]
fn awareness_that_runs_out_is_looked_for_again() {
    let short = (
        "goblin_perceiving.yaml",
        "durationPolicy: Infinite\n",
        "durationPolicy: HasDuration\nduration:\n  type: ScalableFloat\n  value: 0.2\n",
    );
    let setup = changed(&[AROUND, short]).unwrap();
    let mut arena = Arena::new(&setup, 7);
    let perceiving = TagId::of("State.Perceiving");
    let mut stale = 0;
    for _ in 0..120 {
        arena.tick().unwrap();
        let aware = arena.aware_of("goblin-1").len();
        let tags = arena.view("goblin-1").unwrap().tag_count(perceiving);
        if aware > tags {
            stale += 1;
        }
    }
    // An effect runs out at the end of a tick, at most once in 12, and arena sees it in the next.
    assert!(stale <= 10, "{stale} ticks aware without the effect");
    assert_eq!(arena.aware_of("goblin-1"), ["player-1"]);
}

#[test]
fn a_claw_rests_for_1_5_s_after_its_hit() {
    let setup = changed(&[AROUND]).unwrap();
    let mut arena = Arena::new(&setup, 7);
    let mut hits = vec![];
    let mut health = 100.0;
    for tick in 0..600 {
        arena.tick().unwrap();
        let now = arena.value("player-1", "Health").unwrap();
        if now < health {
            hits.push(tick);
        }
        health = now;
    }
    let gaps: Vec<u32> = hits.windows(2).map(|w| w[1] - w[0]).collect();
    // The wind-up of 0.4 s, then 1.5 s, at 60 ticks a second.
    assert!(
        gaps.len() >= 3 && gaps.iter().all(|g| *g >= 114),
        "{gaps:?}"
    );
}
