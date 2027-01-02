//! What the playtests don't show: keys, regions, saves, and documents that arena can't run.

use kepler_arena::{Arena, BODY, DOCUMENTS, Input, Keys, Refused, Setup};
use kepler_content::{check_folder, load_folder};
use kepler_replay::Game;
use kepler_ugas::{Anchor, EffectId, EffectSpec, TagId, apply, remove};
use std::path::Path;
use std::sync::Arc;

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

fn start(changes: &[(&str, &str, &str)]) -> Arena {
    Arena::new(&changed(changes).unwrap(), 7)
}

fn ticks(arena: &mut Arena, ticks: u32) {
    (0..ticks).for_each(|_| arena.tick().unwrap());
}

fn count(arena: &Arena, tag: &str) -> usize {
    let view = arena.view("player-1").unwrap();
    view.tag_count(TagId::of(tag))
}

/// How far the player gets in half a second.
fn way(arena: &mut Arena, input: Input) -> [f32; 2] {
    let place = |arena: &Arena| arena.actors().next().unwrap().position.unwrap();
    let before = place(arena);
    arena.input(&input).unwrap();
    ticks(arena, 30);
    let way = place(arena) - before;
    [way.x, way.z]
}

fn is_near([x, z]: [f32; 2], [other_x, other_z]: [f32; 2]) -> bool {
    (x - other_x).abs() < 0.01 && (z - other_z).abs() < 0.01
}

#[test]
fn the_documents_in_memory_are_those_of_the_folder() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("legacy/entities");
    let reports = check_folder(&folder).unwrap();
    // A text without a document, such as one with only comments, still has a problem that names it.
    let mut files: Vec<_> = reports
        .iter()
        .filter_map(|report| {
            let documents = report.documents.iter().map(|d| &d.source[..]);
            let mut names = documents.chain(report.problems.iter().map(|p| &p.source[..]));
            names.next()
        })
        .collect();
    files.sort_unstable();
    assert_eq!(files, DOCUMENTS.map(|(name, _)| name));

    let from_folder = Arc::new(Setup::new(load_folder(&folder).unwrap()).unwrap());
    let hash = |setup| Arena::new(setup, 7).world().hash().unwrap();
    assert_eq!(hash(&from_folder), hash(&changed(&[]).unwrap()));
}

#[test]
fn a_view_has_everybody_in_the_order_of_the_scene() {
    let arena = start(&[]);
    let seen: Vec<_> = arena
        .actors()
        .map(|a| {
            assert_eq!((&a.shape, a.max_health), (&BODY, Some(100.0)));
            assert_eq!(arena.entity(a.name.unwrap()), Some(a.entity));
            let at = a.position.unwrap();
            let team = a.team.unwrap();
            (
                a.name.unwrap(),
                a.controller,
                team,
                [at.x, at.y, at.z],
                a.health.unwrap(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (
                "player-1",
                "PlayerCharacter",
                "Player",
                [0.0, 0.85, 0.0],
                100.0
            ),
            ("goblin-1", "Goblin", "Enemy", [5.0, 0.85, 3.0], 60.0),
            ("goblin-2", "Goblin", "Enemy", [-4.0, 0.85, 6.0], 100.0),
        ]
    );
    assert_eq!(arena.setup().scene().regions[0].name, "LavaPit");
}

#[test]
fn keys_give_an_input_only_when_something_changes() {
    let mut keys = Keys::new(&changed(&[]).unwrap());
    assert_eq!(keys.set("Key.D", true), [Input::Move([1.0, 0.0])]);
    assert_eq!(keys.set("Key.D", true), []);
    assert_eq!(keys.set("Key.W", true), [Input::Move([1.0, 1.0])]);
    assert_eq!(keys.set("Key.A", true), [Input::Move([0.0, 1.0])]);
    assert_eq!(keys.set("Key.S", true), [Input::Move([0.0, 0.0])]);
    assert_eq!(keys.set("Key.D", false), [Input::Move([-1.0, 0.0])]);
    let fire = [Input::Press("Fire".into())];
    assert_eq!(keys.set("Mouse.LeftButton", true), fire);
    assert_eq!(keys.set("Mouse.LeftButton", true), []);
    assert_eq!(keys.set("Mouse.LeftButton", false), []);
    assert_eq!(keys.set("Mouse.LeftButton", true), fire);
    // `Jump` has a key, but nothing in the game uses it.
    assert_eq!(keys.set("Key.Space", true), []);
}

#[test]
fn a_chord_needs_all_keys_and_another_binding_gives_no_second_press() {
    let from = "      - device: Mouse\n        input: Mouse.LeftButton\n";
    let to = format!(
        "{from}      - {{device: Keyboard, input: Key.F}}\n  - action: Fire\n    inputs: [{{device: Keyboard, input: Key.G}}]\n"
    );
    let mut keys = Keys::new(&changed(&[("onfoot_pc_mapping.yaml", from, &to)]).unwrap());
    let fire = [Input::Press("Fire".into())];
    assert_eq!(keys.set("Key.F", true), []);
    assert_eq!(keys.set("Mouse.LeftButton", true), fire);
    assert_eq!(keys.set("Key.G", true), []);
    assert_eq!(keys.set("Key.F", false), []);
    assert_eq!(keys.set("Key.G", false), []);
    assert_eq!(keys.set("Key.G", true), fire);
}

/// Fire on F and walking right on L, as a player could change them.
fn changed_keys(action: &str, key: &str) -> String {
    match (action, key) {
        ("Fire", "Mouse.LeftButton") => "Key.F".into(),
        ("Move", "Key.D") => "Key.L".into(),
        _ => key.into(),
    }
}

#[test]
fn a_changed_key_does_the_action_and_the_old_one_nothing() {
    let setup = changed(&[]).unwrap();
    let mapping = setup.input_mapping().as_map().unwrap();
    assert_eq!(
        mapping.get("actionSet").and_then(|s| s.as_text()),
        Some("OnFoot")
    );
    let mut keys = Keys::new(&setup);
    assert_eq!(keys.rebind(changed_keys), []);
    assert!(keys.uses("Key.F") && !keys.uses("Mouse.LeftButton"));
    assert_eq!(keys.set("Mouse.LeftButton", true), []);
    assert_eq!(keys.set("Key.D", true), []);
    assert_eq!(keys.set("Key.F", true), [Input::Press("Fire".into())]);
    assert_eq!(keys.set("Key.L", true), [Input::Move([1.0, 0.0])]);
    // And back to the keys of the document. D is still down, so it waits.
    let stop = [Input::Move([0.0, 0.0])];
    assert_eq!(keys.rebind(|_, key| key.into()), stop);
    assert_eq!(keys.set("Key.D", false), []);
    assert_eq!(keys.set("Key.D", true), [Input::Move([1.0, 0.0])]);
}

#[test]
fn a_changed_binding_lets_go_and_a_held_new_key_waits_until_it_goes_up() {
    let mut keys = Keys::new(&changed(&[]).unwrap());
    assert_eq!(keys.set("Key.D", true), [Input::Move([1.0, 0.0])]);
    assert_eq!(keys.set("Key.L", true), []);
    assert_eq!(keys.set("Key.F", true), []);
    // D does nothing now, and L waits.
    assert_eq!(keys.rebind(changed_keys), [Input::Move([0.0, 0.0])]);
    assert_eq!(keys.set("Key.L", false), []);
    assert_eq!(keys.set("Key.F", false), []);
    assert_eq!(keys.set("Key.L", true), [Input::Move([1.0, 0.0])]);
    assert_eq!(keys.set("Key.F", true), [Input::Press("Fire".into())]);

    // A key that went up while the window had no keys counts at its next press.
    let mut keys = Keys::new(&changed(&[]).unwrap());
    assert_eq!(keys.set("Key.F", true), []);
    assert_eq!(keys.rebind(changed_keys), []);
    assert_eq!(keys.release(), []);
    assert_eq!(keys.set("Key.F", true), [Input::Press("Fire".into())]);
}

#[test]
fn a_held_key_waits_only_for_the_binding_that_got_it() {
    let mut keys = Keys::new(&changed(&[]).unwrap());
    assert_eq!(keys.set("Key.D", true), [Input::Move([1.0, 0.0])]);
    // Fire gets D too. Move had it all along, so it keeps walking.
    let fire_on_d = |action: &str, key: &str| match (action, key) {
        ("Fire", "Mouse.LeftButton") => "Key.D".to_owned(),
        _ => key.to_owned(),
    };
    assert_eq!(keys.rebind(fire_on_d), []);
    // A repeat of D while it is held keeps Fire waiting.
    assert_eq!(keys.set("Key.D", true), []);
    assert_eq!(keys.set("Key.D", false), [Input::Move([0.0, 0.0])]);
    let both = [Input::Move([1.0, 0.0]), Input::Press("Fire".into())];
    assert_eq!(keys.set("Key.D", true), both);
}

#[test]
fn a_repeat_of_a_waiting_key_does_nothing_until_it_goes_up() {
    let mut keys = Keys::new(&changed(&[]).unwrap());
    assert_eq!(keys.set("Key.L", true), []);
    assert_eq!(keys.rebind(changed_keys), []);
    assert_eq!(keys.set("Key.L", true), []);
    assert_eq!(keys.set("Key.L", false), []);
    assert_eq!(keys.set("Key.L", true), [Input::Move([1.0, 0.0])]);
}

#[test]
fn walking_goes_every_way_and_two_keys_are_not_faster() {
    let mut arena = start(&[]);
    let half = 2.5 * std::f32::consts::FRAC_1_SQRT_2;
    for (input, expected) in [
        ([1.0, 0.0], [2.5, 0.0]),
        ([0.0, 1.0], [0.0, -2.5]),
        ([-1.0, 0.0], [-2.5, 0.0]),
        ([0.0, -1.0], [0.0, 2.5]),
        ([1.0, 1.0], [half, -half]),
        ([0.5, 0.0], [1.25, 0.0]),
        ([0.0, 0.0], [0.0, 0.0]),
    ] {
        let way = way(&mut arena, Input::Move(input));
        assert!(is_near(way, expected), "{input:?}: {way:?}");
    }
}

/// `State.Cutscene` blocks the action set `OnFoot`.
#[test]
fn a_player_who_cannot_act_stands_still_until_the_next_input() {
    let cutscene = "  value: 5.0  # 5 second cooldown\ngrantedTags:\n  - State.Cutscene\n";
    let from = "  value: 5.0  # 5 second cooldown\ngrantedTags:\n";
    let mut arena = start(&[("fireball_cooldown_effect.yaml", from, cutscene)]);
    let forward = Input::Move([0.0, 1.0]);
    let gone = way(&mut arena, forward.clone());
    assert!(is_near(gone, [0.0, -2.5]), "{gone:?}");
    // Its cooldown is now a cutscene, too.
    arena.input(&Input::Press("Fire".into())).unwrap();
    let gone = way(&mut arena, forward.clone());
    assert!(is_near(gone, [0.0, 0.0]), "{gone:?}");
    ticks(&mut arena, 300);
    assert_eq!(count(&arena, "State.Cutscene"), 0);
    let gone = way(&mut arena, Input::Press("Fire".into()));
    assert!(is_near(gone, [0.0, 0.0]), "{gone:?}");
    assert_eq!(arena.value("player-1", "Mana"), Some(50.0));

    ticks(&mut arena, 300);
    let gone = way(&mut arena, forward);
    assert!(is_near(gone, [0.0, -2.5]), "{gone:?}");
}

#[test]
fn a_press_does_nothing_while_the_player_cannot_act() {
    let from = "  requiredTags:\n    - State.Alive";
    let to = "  requiredTags:\n    - State.Combat";
    let mut arena = start(&[("onfoot_action_set.yaml", from, to)]);
    arena.input(&Input::Press("Fire".into())).unwrap();
    assert_eq!(arena.value("player-1", "Mana"), Some(100.0));
    let gone = way(&mut arena, Input::Move([1.0, 0.0]));
    assert!(is_near(gone, [0.0, 0.0]), "{gone:?}");
}

/// UGAS §18.3: the first look at the regions comes with the scene.
#[test]
fn who_starts_in_the_lava_burns_from_the_start() {
    let arena = start(&[(
        "arena_scene.yaml",
        "origin: [0, 0, 10]",
        "origin: [0, 0, 0]",
    )]);
    assert_eq!(arena.value("player-1", "Health"), Some(95.0));
    // Its edge is 4 m away, and the goblins stand 5.8 m and 7.2 m away.
    assert_eq!(arena.value("goblin-1", "Health"), Some(60.0));
    assert_eq!(arena.regions_of("player-1"), ["LavaPit"]);
    assert!(arena.regions_of("goblin-1").is_empty());
}

/// Two boxes side by side, with the same tag. `Second` starts where `First` ends.
const TWO: (&str, &str, &str) = (
    "arena_scene.yaml",
    "regions:\n",
    "regions:
  - {name: First, shape: Box, origin: [3, 0, 0], halfExtents: [1, 1, 1], appliedEffects: [LavaBurnEffect], grantedTags: [Zone.Hazard.Fire]}
  - {name: Second, shape: Box, origin: [5, 0, 0], halfExtents: [1, 1, 1], grantedTags: [Zone.Hazard.Fire]}
",
);

#[test]
fn a_tag_stays_on_the_way_from_one_region_to_the_next() {
    let mut arena = start(&[TWO]);
    arena.input(&Input::Move([1.0, 0.0])).unwrap();
    let mut seen = vec![];
    for _ in 0..90 {
        ticks(&mut arena, 1);
        let now = (
            arena.regions_of("player-1").join(" "),
            count(&arena, "Zone.Hazard.Fire"),
        );
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    let row = |regions: &str, tags| (regions.to_owned(), tags);
    assert_eq!(
        seen,
        [row("", 0), row("First", 1), row("Second", 1), row("", 0)]
    );
}

#[test]
fn leaving_takes_back_only_what_the_region_gave() {
    let mut arena = start(&[TWO]);
    let applied = |arena: &Arena| arena.world().part_hashes().unwrap()["arena.applied"];
    let nothing = applied(&arena);
    let player = arena.entity("player-1").unwrap();
    let burn = EffectSpec::new(EffectId::of("LavaBurnEffect"));
    apply(arena.world_mut(), player, burn).unwrap();
    arena.input(&Input::Move([1.0, 0.0])).unwrap();
    ticks(&mut arena, 30);
    assert_eq!(count(&arena, "State.Debuff.Burning"), 2);
    ticks(&mut arena, 60);
    assert!(arena.regions_of("player-1").is_empty());
    assert_eq!(count(&arena, "State.Debuff.Burning"), 1);
    assert_eq!(applied(&arena), nothing);
}

/// What the lava does with a second application, and how often the player burns in `First`, in both
/// regions, and in `Second` alone. Then how often after `First` alone, if an effect from elsewhere was
/// there before.
const POLICIES: [(&str, [usize; 3], usize); 6] = [
    ("executionPolicy: RunInParallel", [1, 2, 1], 1),
    // One runs, and the other waits.
    ("executionPolicy: RunInSequence", [1, 1, 1], 1),
    // UGAS §17.4 rule 1: who shares an effect loses it when the first region is left. Its scenario
    // E31 is the same walk.
    ("executionPolicy: RunInMerge", [1, 1, 0], 0),
    // UGAS §9.6: a refresh refers to the oldest one, as a merge does.
    (
        "maxInstances: 1\noverflowPolicy: RefreshDuration",
        [1, 1, 0],
        0,
    ),
    (
        "maxInstances: 1\noverflowPolicy: ReplaceOldest",
        [1, 1, 1],
        0,
    ),
    // `Second` applied nothing, and doesn't try again.
    ("maxInstances: 1\noverflowPolicy: Reject", [1, 1, 0], 1),
];

/// A game where the lava has this policy, and `First` and `Second` both burn.
fn burning(policy: &str, second: &str) -> Arena {
    let regions = format!(
        "regions:
  - {{name: First, shape: Box, origin: [2.5, 0, 0], halfExtents: [1, 1, 1], appliedEffects: [LavaBurnEffect]}}
  - {{name: Second, shape: Box, origin: [{second}, 0, 0], halfExtents: [1, 1, 1], appliedEffects: [LavaBurnEffect]}}
"
    );
    let policy = format!("{policy}\nperiod:\n");
    let mut arena = start(&[
        ("arena_scene.yaml", "regions:\n", &regions),
        ("lava_burn_effect.yaml", "period:\n", &policy),
    ]);
    arena.input(&Input::Move([1.0, 0.0])).unwrap();
    arena
}

#[test]
fn overlapping_regions_share_an_effect_as_its_policy_says() {
    for (policy, [first, both, second], _) in POLICIES {
        let mut arena = burning(policy, "3.5");
        let mut seen = vec![];
        for _ in 0..90 {
            // Each tick runs in another game, which has only the snapshot.
            let snapshot = arena.world().save().unwrap();
            arena = burning(policy, "3.5");
            arena.world_mut().load(&snapshot).unwrap();
            ticks(&mut arena, 1);
            let now = (
                arena.regions_of("player-1").join(" "),
                count(&arena, "State.Debuff.Burning"),
            );
            if seen.last() != Some(&now) {
                seen.push(now);
            }
        }
        let row = |regions: &str, burns| (regions.to_owned(), burns);
        let expected = [
            row("", 0),
            row("First", first),
            row("First Second", both),
            row("Second", second),
            row("", 0),
        ];
        assert_eq!(seen, expected, "{policy}");
    }
}

/// A save document made in the region has what is left after the region.
#[test]
fn an_effect_from_elsewhere_stays_unless_the_region_shares_it() {
    for (policy, _, left) in POLICIES {
        let mut arena = burning(policy, "100");
        let player = arena.entity("player-1").unwrap();
        let burn = EffectSpec::new(EffectId::of("LavaBurnEffect"));
        apply(arena.world_mut(), player, burn).unwrap();
        ticks(&mut arena, 30);
        assert_eq!(arena.regions_of("player-1"), ["First"]);
        let document = arena.save_document("player-1").unwrap();
        assert_eq!(document.active_effects.len(), left, "{policy}");
        ticks(&mut arena, 30);
        assert!(arena.regions_of("player-1").is_empty());
        assert_eq!(count(&arena, "State.Debuff.Burning"), left, "{policy}");
    }
}

/// The lava now takes so much that a second one beyond the first is no number any more. It waits for
/// the first to end, so the first can't end either.
#[test]
fn an_effect_that_cannot_end_now_ends_later() {
    let lava = "lava_burn_effect.yaml";
    let much = format!("value: -1{}.0", "0".repeat(308));
    let mut arena = start(&[
        TWO,
        (lava, "attribute: Health", "attribute: AttackPower"),
        (lava, "value: -5.0", &much),
        (
            lava,
            "period:\n",
            "executionPolicy: RunInSequence\nperiod:\n",
        ),
    ]);
    arena.input(&Input::Move([1.0, 0.0])).unwrap();
    ticks(&mut arena, 30);
    assert_eq!(arena.regions_of("player-1"), ["First"]);
    let player = arena.entity("player-1").unwrap();
    let burn = EffectSpec::new(EffectId::of("LavaBurnEffect"));
    let waiting = apply(arena.world_mut(), player, burn).unwrap().handle;
    ticks(&mut arena, 24);
    assert_eq!(arena.regions_of("player-1"), ["Second"]);
    assert_eq!(count(&arena, "State.Debuff.Burning"), 1);
    assert!(remove(arena.world_mut(), player, waiting).unwrap());
    ticks(&mut arena, 1);
    assert_eq!(count(&arena, "State.Debuff.Burning"), 0);
}

/// UGAS measures from the feet.
#[test]
fn ugas_knows_where_everybody_stands() {
    let mut arena = start(&[]);
    ticks(&mut arena, 10);
    for (name, [x, z]) in [("player-1", [0.0, 0.0]), ("goblin-1", [5.0, 3.0])] {
        let anchors = arena.world().read::<Anchor>();
        let feet = anchors.get(arena.entity(name).unwrap()).unwrap().position;
        let near = feet
            .iter()
            .zip([x, 0.0, z])
            .all(|(a, b)| (a - b).abs() < 0.03);
        assert!(near, "{name}: {feet:?}");
    }
}

/// UGAS §14.2 has no generated effect of a region in a save.
#[test]
fn a_save_document_has_no_effects_of_a_region() {
    let mut arena = start(&[(
        "arena_scene.yaml",
        "origin: [0, 0, 10]",
        "origin: [0, 0, 0]",
    )]);
    arena.input(&Input::Press("Fire".into())).unwrap();
    let document = arena.save_document("player-1").unwrap();
    let effects = document.active_effects.iter().map(|r| &r.effect_class[..]);
    assert_eq!(effects.collect::<Vec<_>>(), ["FireballCooldown_5s"]);
    assert_eq!(document.owner_actor_id, "player-1");
    // The game itself goes on burning.
    assert_eq!(count(&arena, "State.Debuff.Burning"), 1);
    assert_eq!(count(&arena, "Zone.Hazard.Fire"), 1);
    assert!(arena.save_document("nobody").is_err());
}

#[test]
fn the_notes_say_what_does_nothing_yet() {
    let setup = changed(&[]).unwrap();
    let ours = setup
        .notes()
        .iter()
        .filter(|n| n.source.starts_with("onfoot"));
    let ours: Vec<_> = ours.map(|n| (&n.source[..], &n.path[..])).collect();
    let mapping = "onfoot_pc_mapping.yaml";
    assert_eq!(
        ours,
        [
            ("onfoot_action_set.yaml", "/inputBuffer"),
            (mapping, "/bindings/1/action"),
            (mapping, "/bindings/2/action"),
            (mapping, "/bindings/4/action"),
            (mapping, "/bindings/5/action"),
            (mapping, "/bindings/6/action"),
            (mapping, "/bindings/7/action"),
            (mapping, "/bindings/8/action"),
        ]
    );
    let (from, to) = ("- action: Fire", "- action: Jump");
    let without = changed(&[(mapping, from, to)]).unwrap();
    let last = without.notes().last().unwrap();
    assert_eq!(last.message, "no key does `Fire`");
}

#[test]
fn what_arena_cannot_run_is_refused_with_its_place() {
    let scene = "arena_scene.yaml";
    let mapping = "onfoot_pc_mapping.yaml";
    let set = "onfoot_action_set.yaml";
    let player =
        "    playerIndex: 0  # the first local player's input is routed to this instance (§11.9)\n";
    let fire = "        input: Mouse.LeftButton\n";
    let held = "        input: Mouse.LeftButton\n    holdThreshold: 0.5\n";
    let sideways = "      left:\n        device: Keyboard\n        input: Key.A\n";
    for (file, from, to, path) in [
        (scene, player, "", "/placements"),
        (scene, "playerIndex: 0", "playerIndex: 1", "/placements"),
        (
            scene,
            "position: [5, 0, 3]",
            "position: [5, 0, 3000000000]",
            "/placements/1/position",
        ),
        (scene, "radius: 4", "radius: 4000000000", "/regions/0"),
        (mapping, "platform: PC", "platform: VR", "/platform"),
        (mapping, fire, held, "/bindings/0/holdThreshold"),
        (mapping, sideways, "", "/bindings/3/compositeInputs"),
        (set, "  - Fire\n", "", "/bindings/0/action"),
        (
            "arena_controllers.yaml",
            "inputId: Fire",
            "inputId: Move",
            "/bindings/3/action",
        ),
        (
            "fire_action.yaml",
            "OnPressed",
            "OnReleased",
            "/triggerBehavior",
        ),
        ("fire_action.yaml", "Digital", "Axis1D", "/valueType"),
        ("onfoot_actions.yaml", "Axis2D", "Axis3D", "/valueType"),
    ] {
        let Refused(problems) = changed(&[(file, from, to)]).expect_err(to);
        let paths: Vec<_> = problems.iter().map(|p| &p.path[..]).collect();
        assert_eq!(paths, [path], "{problems:?}");
    }
    // What `kepler-content` refuses comes through.
    let Refused(problems) = changed(&[(scene, "radius: 4", "radius: no")]).unwrap_err();
    assert!(problems.iter().any(|p| p.source == scene), "{problems:?}");
}

#[test]
fn a_game_without_input_documents_is_refused() {
    let kept = DOCUMENTS.into_iter();
    let kept: Vec<_> = kept
        .filter(|(name, _)| *name != "onfoot_pc_mapping.yaml")
        .collect();
    let refused = Setup::from_texts(&kept).unwrap_err();
    let message = "the whole game: arena needs exactly one InputMapping, and has 0";
    assert!(refused.to_string().contains(message), "{refused}");
}
