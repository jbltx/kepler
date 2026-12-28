//! Goblins that somebody drives: decisions, their deadline in ticks, and replays without anybody.

use kepler_arena::{Arena, DEADLINE, DOCUMENTS, Decision, Input, NotTaken, Setup};
use kepler_replay::{Game, Recorder, play};
use std::sync::Arc;

fn setup() -> Arc<Setup> {
    Arc::new(Setup::from_texts(&DOCUMENTS).unwrap())
}

fn decide(character: &str, decision: Decision) -> Input {
    Input::Decide {
        character: character.into(),
        decision,
    }
}

fn feet(arena: &Arena, name: &str) -> [f64; 3] {
    arena.sight(name).unwrap().me.position
}

fn advance(arena: &mut Arena, ticks: u64) {
    for _ in 0..ticks {
        arena.tick().unwrap();
    }
}

/// Walks goblin-1 from where it starts towards the hero, until it sees the hero.
fn walk_until_it_sees(arena: &mut Arena) {
    arena
        .input(&decide("goblin-1", Decision::Walk([-1.0, -0.6])))
        .unwrap();
    for _ in 0..DEADLINE {
        if !arena.sight("goblin-1").unwrap().sees.is_empty() {
            return;
        }
        arena.tick().unwrap();
    }
    panic!("goblin-1 never saw the hero");
}

#[test]
fn a_goblin_walks_where_it_decided_until_the_deadline() {
    let setup = setup();
    let mut arena = Arena::new(&setup, 7);
    let start = feet(&arena, "goblin-1");
    arena
        .input(&decide("goblin-1", Decision::Walk([1.0, 0.0])))
        .unwrap();
    let sight = arena.sight("goblin-1").unwrap();
    assert_eq!(sight.decision, Some(Decision::Walk([1.0, 0.0])));
    assert_eq!(sight.until, Some(DEADLINE));
    advance(&mut arena, 60);
    let after = feet(&arena, "goblin-1");
    // Three metres a second, its chase speed.
    assert!(
        (after[0] - start[0] - 3.0).abs() < 0.1,
        "{start:?} {after:?}"
    );
    assert!((after[2] - start[2]).abs() < 0.01, "{start:?} {after:?}");
    assert!(arena.sight("goblin-1").unwrap().facing[0] > 0.0);
    advance(&mut arena, DEADLINE - 60);
    let sight = arena.sight("goblin-1").unwrap();
    assert_eq!((sight.decision, sight.until), (None, None));
    // By itself it sees nobody from there, so it stands.
    let stopped = feet(&arena, "goblin-1");
    advance(&mut arena, 30);
    assert!((feet(&arena, "goblin-1")[0] - stopped[0]).abs() < 0.01);
    // The other goblin decides by itself all along.
    assert_eq!(arena.sight("goblin-2").unwrap().decision, None);
}

#[test]
fn a_newer_decision_takes_over_and_restarts_the_deadline() {
    let setup = setup();
    let mut arena = Arena::new(&setup, 7);
    arena
        .input(&decide("goblin-1", Decision::Walk([1.0, 0.0])))
        .unwrap();
    advance(&mut arena, 30);
    arena.input(&decide("goblin-1", Decision::Stand)).unwrap();
    assert_eq!(arena.sight("goblin-1").unwrap().until, Some(30 + DEADLINE));
    let there = feet(&arena, "goblin-1");
    advance(&mut arena, 60);
    assert!((feet(&arena, "goblin-1")[0] - there[0]).abs() < 0.01);
}

#[test]
fn a_goblin_chases_only_whom_it_sees_and_claws_it() {
    let setup = setup();
    let mut arena = Arena::new(&setup, 7);
    // It looks away from the hero at the start.
    let chase = decide("goblin-1", Decision::Chase("player-1".into()));
    assert_eq!(
        arena.input(&chase),
        Err(NotTaken::Unseen {
            character: "goblin-1".into(),
            target: "player-1".into(),
        })
    );
    walk_until_it_sees(&mut arena);
    let sight = arena.sight("goblin-1").unwrap();
    assert_eq!(sight.sees[0].name, "player-1");
    assert_eq!(sight.sees[0].team.as_deref(), Some("Player"));
    let health = arena.value("player-1", "Health").unwrap();
    arena.input(&chase).unwrap();
    advance(&mut arena, DEADLINE);
    assert!(arena.value("player-1", "Health").unwrap() < health);
}

#[test]
fn decisions_that_make_no_sense_are_refused() {
    let setup = setup();
    let mut arena = Arena::new(&setup, 7);
    let hash = arena.world().hash().unwrap();
    for (input, refused) in [
        (
            decide("player-1", Decision::Stand),
            NotTaken::Undriven("player-1".into()),
        ),
        (
            decide("nobody", Decision::Stand),
            NotTaken::Undriven("nobody".into()),
        ),
        (
            decide("goblin-1", Decision::Walk([1.5, 0.0])),
            NotTaken::Walk([1.5, 0.0]),
        ),
        (
            decide("goblin-1", Decision::Chase("nobody".into())),
            NotTaken::Unseen {
                character: "goblin-1".into(),
                target: "nobody".into(),
            },
        ),
    ] {
        assert_eq!(arena.input(&input), Err(refused));
    }
    let nan = decide("goblin-1", Decision::Walk([f32::NAN, 0.0]));
    assert!(matches!(arena.input(&nan), Err(NotTaken::Walk(_))));
    assert_eq!(arena.world().hash().unwrap(), hash);
}

/// A decision of whoever drove the goblin is an input of the journal, so the replay plays without
/// them. A snapshot holds the decisions that hold.
#[test]
fn a_replay_of_decisions_gives_the_same_hashes() {
    let setup = setup();
    let mut recorder = Recorder::new(Arena::new(&setup, 7), setup.header(7), 50);
    recorder
        .input(decide("goblin-1", Decision::Walk([-1.0, -0.6])))
        .unwrap();
    recorder.advance(80).unwrap();
    recorder
        .input(decide("goblin-1", Decision::Chase("player-1".into())))
        .unwrap();
    recorder.advance(40).unwrap();
    recorder.input(Input::Move([1.0, 0.0])).unwrap();
    recorder.advance(200).unwrap();
    let (replay, game) = recorder.finish().unwrap();
    let fresh = || Arena::new(&setup, 7);
    let again = play(&replay, fresh(), fresh).unwrap();
    assert_eq!(again.world().hash(), game.world().hash());

    // Without the decisions the run is another one.
    let mut alone = fresh();
    advance(&mut alone, 80);
    advance(&mut alone, 40);
    alone.input(&Input::Move([1.0, 0.0])).unwrap();
    advance(&mut alone, 200);
    assert_ne!(alone.world().hash(), game.world().hash());
}

/// A hero of 5 Health, so that the lava or one claw takes all of it.
fn weak_hero() -> Arena {
    let texts = DOCUMENTS.map(|(name, text)| {
        let text = if name == "arena_scene.yaml" {
            let weak = "    team: Player\n    attributeOverrides:\n      Health: 5\n";
            text.replacen("    team: Player\n", weak, 1)
        } else {
            text.to_owned()
        };
        (name, text)
    });
    let texts: Vec<_> = texts.iter().map(|(n, t)| (*n, &t[..])).collect();
    Arena::new(&Arc::new(Setup::from_texts(&texts).unwrap()), 7)
}

#[test]
fn a_goblin_whose_target_went_down_does_what_it_does_by_itself() {
    let mut arena = weak_hero();
    // The hero walks into the lava, if a claw doesn't come first.
    arena.input(&Input::Move([0.0, -1.0])).unwrap();
    walk_until_it_sees(&mut arena);
    arena
        .input(&decide("goblin-1", Decision::Chase("player-1".into())))
        .unwrap();
    let chase = Some(Decision::Chase("player-1".into()));
    assert_eq!(arena.sight("goblin-1").unwrap().decision, chase);
    let mut down_at = None;
    for _ in 0..DEADLINE - 30 {
        arena.tick().unwrap();
        if arena.value("player-1", "Health") == Some(0.0) {
            down_at = Some(feet(&arena, "goblin-1"));
            break;
        }
    }
    let there = down_at.expect("the hero never went down");
    advance(&mut arena, 20);
    // The fall ended the decision, and by itself it sees nobody.
    assert_eq!(arena.sight("goblin-1").unwrap().decision, None);
    let now = feet(&arena, "goblin-1");
    assert!(
        (0..3).all(|i| (now[i] - there[i]).abs() < 0.05),
        "{there:?} {now:?}"
    );
}

#[test]
fn a_walk_of_zero_stands_and_keeps_the_facing() {
    let setup = setup();
    let mut arena = Arena::new(&setup, 7);
    let (start, facing) = (
        feet(&arena, "goblin-1"),
        arena.sight("goblin-1").unwrap().facing,
    );
    arena
        .input(&decide("goblin-1", Decision::Walk([0.0, 0.0])))
        .unwrap();
    advance(&mut arena, 30);
    let sight = arena.sight("goblin-1").unwrap();
    assert_eq!((sight.me.position, sight.facing), (start, facing));
}

#[test]
fn a_refused_decision_says_why_in_words() {
    let said = [
        NotTaken::Walk([1.5, 0.0]).to_string(),
        NotTaken::Undriven("player-1".into()).to_string(),
        NotTaken::Unseen {
            character: "goblin-1".into(),
            target: "player-1".into(),
        }
        .to_string(),
        NotTaken::Down("player-1".into()).to_string(),
    ];
    assert_eq!(
        said,
        [
            "[1.5, 0.0] isn't two numbers from -1 to 1",
            "nobody called `player-1` walks by itself, so nobody can decide for it",
            "`goblin-1` doesn't see `player-1`",
            "`player-1` is down, so nobody can chase it",
        ]
    );
}

/// The documents, with a hero of 5 Health that stands up again three ticks after it goes down.
fn frail_hero() -> Arc<Setup> {
    let mut texts = DOCUMENTS.map(|(name, text)| (name, text.to_owned()));
    for (file, from, to) in [
        (
            "arena_scene.yaml",
            "    team: Player\n",
            "    team: Player\n    attributeOverrides:\n      Health: 5\n",
        ),
        (
            "rounds_rules.yaml",
            "defaultBaseValue: 3.0",
            "defaultBaseValue: 0.05",
        ),
    ] {
        let (_, text) = texts.iter_mut().find(|(name, _)| *name == file).unwrap();
        assert!(text.contains(from), "{file} has no {from:?}");
        *text = text.replacen(from, to, 1);
    }
    let texts: Vec<_> = texts
        .iter()
        .map(|(name, text)| (*name, &text[..]))
        .collect();
    Arc::new(Setup::from_texts(&texts).unwrap())
}

fn is_down(arena: &Arena, name: &str) -> bool {
    arena.actors().any(|a| a.name == Some(name) && a.is_down)
}

/// The hero stands up again as the same entity. A chase order on its last life must not hold for
/// the new one, which the goblin never saw.
#[test]
fn a_chase_ends_when_its_target_goes_down_even_if_it_stands_up_before_the_deadline() {
    let setup = frail_hero();
    let mut arena = Arena::new(&setup, 7);
    walk_until_it_sees(&mut arena);
    arena
        .input(&decide("goblin-1", Decision::Chase("player-1".into())))
        .unwrap();
    let until = arena.sight("goblin-1").unwrap().until.unwrap();
    while !is_down(&arena, "player-1") {
        assert!(arena.world().tick() < until, "the hero never went down");
        arena.tick().unwrap();
    }
    assert_eq!(arena.sight("goblin-1").unwrap().decision, None);
    while is_down(&arena, "player-1") {
        arena.tick().unwrap();
    }
    assert!(arena.world().tick() < until, "the hero stood up too late");
    let sight = arena.sight("goblin-1").unwrap();
    assert_eq!((sight.decision, sight.until), (None, None));
}

/// A goblin looks only every few ticks, so it may still see a hero who just went down. A chase
/// order on it would hold for the hero's next life, which the goblin never saw.
#[test]
fn a_chase_on_whom_it_saw_before_the_fall_is_refused() {
    let setup = frail_hero();
    let mut arena = Arena::new(&setup, 7);
    walk_until_it_sees(&mut arena);
    let chase = decide("goblin-1", Decision::Chase("player-1".into()));
    arena.input(&chase).unwrap();
    while !is_down(&arena, "player-1") {
        arena.tick().unwrap();
    }
    assert_eq!(arena.input(&chase), Err(NotTaken::Down("player-1".into())));
    while is_down(&arena, "player-1") {
        arena.tick().unwrap();
    }
    assert_eq!(arena.sight("goblin-1").unwrap().decision, None);
}
