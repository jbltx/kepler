//! Goblins that somebody drives: decisions, their deadline in ticks, and replays without anybody.

use kepler_arena::{
    Action, Arena, DEADLINE, DOCUMENTS, Death, Decision, Input, MOST_WORDS, NotTaken, RoundState,
    SAYS_FOR, Setup,
};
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

fn say(character: &str, words: &str) -> Input {
    Input::Say {
        character: character.into(),
        words: words.into(),
    }
}

/// What somebody says now, as arena tells whoever draws it.
fn says(arena: &Arena, name: &str) -> Option<String> {
    let mut actors = arena.actors();
    actors.find(|a| a.name == Some(name)).unwrap().says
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

#[test]
fn words_show_for_their_time_and_change_nothing_that_the_goblin_does() {
    let setup = setup();
    let mut arena = Arena::new(&setup, 7);
    let mut quiet = Arena::new(&setup, 7);
    for game in [&mut arena, &mut quiet] {
        game.input(&decide("goblin-1", Decision::Walk([1.0, 0.0])))
            .unwrap();
    }
    advance(&mut arena, 10);
    advance(&mut quiet, 10);
    arena.input(&say("goblin-1", "Who goes there?")).unwrap();
    assert_eq!(says(&arena, "goblin-1").as_deref(), Some("Who goes there?"));
    assert_eq!(says(&arena, "goblin-2"), None);
    // Words don't end the decision, and a new decision doesn't end the words.
    assert_eq!(
        arena.sight("goblin-1").unwrap().decision,
        Some(Decision::Walk([1.0, 0.0]))
    );
    advance(&mut arena, 50);
    advance(&mut quiet, 50);
    assert_eq!(feet(&arena, "goblin-1"), feet(&quiet, "goblin-1"));
    arena.input(&decide("goblin-1", Decision::Stand)).unwrap();
    assert!(says(&arena, "goblin-1").is_some());
    // Up to the last tick of its time, and not after. The next tick forgets them.
    advance(&mut arena, SAYS_FOR - 50 - 1);
    assert!(says(&arena, "goblin-1").is_some());
    advance(&mut arena, 1);
    assert_eq!(says(&arena, "goblin-1"), None);
    // The words left no trace: the same run with words that ended at once.
    let mut ended = Arena::new(&setup, 7);
    ended
        .input(&decide("goblin-1", Decision::Walk([1.0, 0.0])))
        .unwrap();
    advance(&mut ended, 10);
    ended.input(&say("goblin-1", "Who goes there?")).unwrap();
    ended.input(&say("goblin-1", "")).unwrap();
    assert_eq!(says(&ended, "goblin-1"), None);
    advance(&mut ended, 50);
    ended.input(&decide("goblin-1", Decision::Stand)).unwrap();
    advance(&mut ended, SAYS_FOR - 50);
    assert_ne!(ended.world().hash(), arena.world().hash());
    advance(&mut ended, 1);
    advance(&mut arena, 1);
    assert_eq!(ended.world().hash(), arena.world().hash());
}

#[test]
fn words_stay_text_and_wrong_words_are_refused() {
    let setup = setup();
    let mut arena = Arena::new(&setup, 7);
    let hash = arena.world().hash().unwrap();
    let long = "a".repeat(MOST_WORDS + 1);
    for (input, refused) in [
        (say("player-1", "hi"), NotTaken::Undriven("player-1".into())),
        (say("nobody", "hi"), NotTaken::Undriven("nobody".into())),
        (say("goblin-1", &long), NotTaken::Words("goblin-1".into())),
        (
            say("goblin-1", "two\nlines"),
            NotTaken::Words("goblin-1".into()),
        ),
        (
            say("goblin-1", "\u{1b}[31m"),
            NotTaken::Words("goblin-1".into()),
        ),
    ] {
        assert_eq!(arena.input(&input), Err(refused));
    }
    assert_eq!(arena.world().hash().unwrap(), hash);
    // What looks like markup or a value of a screen is only text.
    let markup = "<b>{health}</b> & [i]";
    arena.input(&say("goblin-1", markup)).unwrap();
    assert_eq!(says(&arena, "goblin-1").as_deref(), Some(markup));
    let most = "é".repeat(MOST_WORDS / 2);
    arena.input(&say("goblin-1", &most)).unwrap();
    assert_eq!(says(&arena, "goblin-1"), Some(most));
}

#[test]
fn an_action_is_a_decision_or_words() {
    let action = |json: &str| serde_json::from_str::<Action>(json).map(|a| a.input("goblin-1"));
    assert_eq!(
        action(r#""stand""#).unwrap(),
        decide("goblin-1", Decision::Stand)
    );
    assert_eq!(
        action(r#"{"chase": "player-1"}"#).unwrap(),
        decide("goblin-1", Decision::Chase("player-1".into()))
    );
    assert_eq!(action(r#"{"say": "Grr"}"#).unwrap(), say("goblin-1", "Grr"));
    assert!(action(r#"{"say": "Grr", "walk": [1, 0]}"#).is_err());
    assert!(action(r#"{"say": 3}"#).is_err());
    // Only the form with the key: no positional array, no empty map, no key twice.
    for wrong in [
        r#"["Grr"]"#,
        r#"[["Grr"]]"#,
        "{}",
        r#"{"say": "a", "say": "b"}"#,
    ] {
        assert!(action(wrong).is_err(), "{wrong}");
    }
}

/// Words are inputs of the journal too, so a replay shows them at the same ticks.
#[test]
fn a_replay_says_the_same_words_at_the_same_ticks() {
    let setup = setup();
    let mut recorder = Recorder::new(Arena::new(&setup, 7), setup.header(7), 50);
    recorder.advance(5).unwrap();
    recorder.input(say("goblin-1", "Grr")).unwrap();
    recorder.advance(100).unwrap();
    recorder.input(say("goblin-2", "Over here!")).unwrap();
    recorder.advance(20).unwrap();
    let (replay, game) = recorder.finish().unwrap();
    let fresh = || Arena::new(&setup, 7);
    let again = play(&replay, fresh(), fresh).unwrap();
    assert_eq!(again.world().hash(), game.world().hash());
    assert_eq!(says(&again, "goblin-1").as_deref(), Some("Grr"));
    assert_eq!(says(&again, "goblin-2").as_deref(), Some("Over here!"));
    // A snapshot from the middle holds the words, so a rollback shows them.
    let mut alone = fresh();
    advance(&mut alone, 125);
    assert_ne!(alone.world().hash(), game.world().hash());
}

fn deaths(arena: &Arena, name: &str) -> Vec<String> {
    let sight = arena.sight(name).unwrap();
    sight.deaths.into_iter().map(|d| d.name).collect()
}

/// A session can tell a death from losing sight: the sight keeps who went down while the goblin
/// was aware of them, for the whole round, also after the hero stands up again.
#[test]
fn a_driven_goblin_keeps_the_deaths_it_saw_and_the_round_says_how_it_ended() {
    let mut arena = weak_hero();
    // goblin-2 is driven too, but it sees nobody.
    arena.input(&say("goblin-2", "")).unwrap();
    arena.input(&Input::Move([0.0, -1.0])).unwrap();
    walk_until_it_sees(&mut arena);
    // Chasing it, the goblin sees it go down.
    let chase = decide("goblin-1", Decision::Chase("player-1".into()));
    arena.input(&chase).unwrap();
    let sight = arena.sight("goblin-1").unwrap();
    assert_eq!((sight.round, sight.lives), (RoundState::Running, 2));
    assert_eq!(sight.deaths, []);
    let mut fell = None;
    for _ in 0..DEADLINE {
        let tick = arena.world().tick();
        arena.tick().unwrap();
        if is_down(&arena, "player-1") {
            fell = Some(tick);
            break;
        }
    }
    let fell = fell.expect("the hero never went down");
    assert_eq!(arena.aware_of("goblin-2"), Vec::<String>::new());
    let sight = arena.sight("goblin-1").unwrap();
    // It hasn't looked since, but it sees no ragdoll.
    assert_eq!(sight.sees, []);
    let death = Death {
        name: "player-1".into(),
        tick: fell,
    };
    assert_eq!((sight.round, sight.lives), (RoundState::Running, 1));
    assert_eq!(sight.deaths, std::slice::from_ref(&death));
    assert_eq!(deaths(&arena, "goblin-2"), Vec::<String>::new());
    while is_down(&arena, "player-1") {
        arena.tick().unwrap();
    }
    assert_eq!(arena.sight("goblin-1").unwrap().deaths, [death]);
    arena.input(&Input::Move([0.0, -1.0])).unwrap();
    while arena.outcome().is_none() {
        arena.tick().unwrap();
    }
    let sight = arena.sight("goblin-1").unwrap();
    assert_eq!((sight.round, sight.lives), (RoundState::Lost, 0));
    // A new round forgets them.
    arena.input(&Input::Restart).unwrap();
    let sight = arena.sight("goblin-1").unwrap();
    assert_eq!((sight.round, sight.lives), (RoundState::Running, 2));
    assert_eq!(sight.deaths, []);
}

/// A goblin that went down still senses: it lies where its ragdoll is, and says that it died.
#[test]
fn a_driven_goblin_that_went_down_still_senses_its_own_death() {
    let mut texts = DOCUMENTS.map(|(name, text)| (name, text.to_owned()));
    // Everybody in the lava: the hero falls first, then a second later both goblins do.
    for (from, to) in [
        (
            "    position: [0, 0, 0]\n    team: Player\n",
            "    position: [0, 0, 10]\n    team: Player\n    attributeOverrides:\n      Health: 5\n",
        ),
        ("position: [5, 0, 3]", "position: [1, 0, 10]"),
        ("      Health: 60\n", "      Health: 10\n"),
        (
            "    position: [-4, 0, 6]\n",
            "    position: [-1, 0, 10]\n    attributeOverrides:\n      Health: 10\n",
        ),
    ] {
        let (_, text) = texts
            .iter_mut()
            .find(|(name, _)| *name == "arena_scene.yaml")
            .unwrap();
        assert!(text.contains(from), "the scene has no {from:?}");
        *text = text.replacen(from, to, 1);
    }
    let texts: Vec<_> = texts.iter().map(|(n, t)| (*n, &t[..])).collect();
    let mut arena = Arena::new(&Arc::new(Setup::from_texts(&texts).unwrap()), 7);
    arena.input(&say("goblin-1", "")).unwrap();
    while arena.outcome().is_none() {
        assert!(arena.world().tick() < 600, "the round never ended");
        arena.tick().unwrap();
    }
    assert!(is_down(&arena, "goblin-1"));
    let sight = arena
        .sight("goblin-1")
        .expect("a goblin that is down senses");
    assert_eq!(sight.round, RoundState::Won);
    assert!(deaths(&arena, "goblin-1").contains(&"goblin-1".to_owned()));
    assert_eq!(sight.me.health, Some(0.0));
    assert_eq!(sight.sees, []);
    // Its pelvis lies near where it went down, in the lava.
    let [x, _, z] = sight.me.position;
    assert!((x - 1.0).abs() < 1.0 && (z - 10.0).abs() < 1.0, "{x} {z}");
}

/// A goblin stands in the lava and looks at the hero, who stays out of it. Once the goblin is down,
/// it sees nobody, also before it would look again.
#[test]
fn a_driven_goblin_that_went_down_while_it_saw_the_hero_sees_nobody() {
    let mut texts = DOCUMENTS.map(|(name, text)| (name, text.to_owned()));
    for (from, to) in [
        ("    position: [0, 0, 0]\n", "    position: [0, 0, 5]\n"),
        (
            "position: [5, 0, 3]",
            "position: [0, 0, 10]\n    rotation: [0, 1, 0, 0]",
        ),
        ("      Health: 60\n", "      Health: 10\n"),
        // Far from the hero, so it doesn't claw it.
        (
            "    position: [-4, 0, 6]\n",
            "    position: [-20, 0, -20]\n",
        ),
    ] {
        let (_, text) = texts
            .iter_mut()
            .find(|(name, _)| *name == "arena_scene.yaml")
            .unwrap();
        assert!(text.contains(from), "the scene has no {from:?}");
        *text = text.replacen(from, to, 1);
    }
    let texts: Vec<_> = texts.iter().map(|(n, t)| (*n, &t[..])).collect();
    let mut arena = Arena::new(&Arc::new(Setup::from_texts(&texts).unwrap()), 7);
    let mut saw = false;
    while !is_down(&arena, "goblin-1") {
        assert!(arena.world().tick() < 600, "goblin-1 never went down");
        saw = !arena.sight("goblin-1").unwrap().sees.is_empty();
        arena.input(&decide("goblin-1", Decision::Stand)).unwrap();
        arena.tick().unwrap();
    }
    assert!(saw, "goblin-1 didn't see the hero as it went down");
    assert!(!is_down(&arena, "player-1"));
    assert_eq!(arena.aware_of("goblin-1"), ["player-1"]);
    assert_eq!(arena.sight("goblin-1").unwrap().sees, []);
}
