//! From documents to a running game: the example of the UGAS specification, and what `load`
//! refuses.

use kepler_content::{
    Format, Game, Kind, Load, Problem, Report, Scene, Shape, check, check_folder, load, load_folder,
};
use kepler_ecs::{Entity, Schedule, World};
use kepler_ugas::content::{
    AbilityDef, AbilityGrant, Affiliation, Content, Duration, EffectDef, ExecutionPolicy,
    Magnitude, Modifier, Operation, OverflowPolicy, Period, Tag, Task,
};
use kepler_ugas::{
    AbilityId, Anchor, AttributeId, CurveId, EffectId, InputId, TagId, add_controller, install,
    view,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn schemas() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../gates/ugas/schemas")
}

/// The example of the specification, without its asynchronous abilities, which the engine doesn't
/// run yet.
fn example() -> Vec<Report> {
    let mut reports = check_folder(&schemas().join("examples")).unwrap();
    reports.retain(|r| {
        r.documents
            .iter()
            .all(|d| d.source != "async_abilities.yaml")
    });
    reports
}

fn example_game() -> Game {
    let loaded = load(example());
    assert_eq!(loaded.problems, []);
    loaded.game.unwrap()
}

/// Loads YAML texts, each with its name.
fn load_texts(texts: &[(&str, &str)]) -> Load {
    let reports = texts
        .iter()
        .map(|(name, text)| check(name, text, Format::Yaml));
    load(reports.collect())
}

/// Each problem as its text, rule and path.
fn found(problems: &[Problem]) -> Vec<(&str, &str, &str)> {
    problems
        .iter()
        .map(|p| (p.source.as_str(), p.rule, p.path.as_str()))
        .collect()
}

fn messages(problems: &[Problem]) -> Vec<&str> {
    problems.iter().map(|p| p.message.as_str()).collect()
}

/// The example with one more text, or with another one in the place of its own.
fn example_with(name: &str, text: &str) -> Load {
    let mut reports = example();
    reports.retain(|r| r.documents.iter().all(|d| d.source != name));
    reports.push(check(name, text, Format::Yaml));
    load(reports)
}

/// A document of the example, with a part of its text changed.
fn example_changed(name: &str, from: &str, to: &str) -> Load {
    let text = std::fs::read_to_string(schemas().join("examples").join(name)).unwrap();
    assert!(text.contains(from), "{name} has no {from:?}");
    example_with(name, &text.replacen(from, to, 1))
}

struct Play {
    world: World,
    schedule: Schedule,
    entities: BTreeMap<String, Entity>,
    player: Entity,
}

impl Play {
    fn new(game: &Game) -> Self {
        let content = Content::new(game.definitions.clone()).unwrap();
        assert_eq!(content.warnings(), []);
        let mut world = World::new();
        install(&mut world, Arc::new(content));
        let mut schedule = Schedule::new();
        schedule.add("ugas", kepler_ugas::tick);
        let mut entities = BTreeMap::new();
        let mut player = None;
        for placement in &game.scenes[0].placements {
            let entity = world.spawn();
            add_controller(&mut world, entity, placement.config, 7).unwrap();
            if let Some(position) = placement.position {
                world.insert(entity, Anchor { position });
            }
            if placement.player == Some(0) {
                player = Some(entity);
            }
            entities.insert(placement.instance.clone().unwrap(), entity);
        }
        Self {
            world,
            schedule,
            entities,
            player: player.unwrap(),
        }
    }

    fn value(&self, entity: &str, attribute: &str) -> Option<f64> {
        let view = view(&self.world, self.entities[entity]).unwrap();
        view.current(AttributeId::of(attribute))
    }

    fn has(&self, entity: &str, tag: &str) -> bool {
        let view = view(&self.world, self.entities[entity]).unwrap();
        view.tag_count(TagId::of(tag)) > 0
    }
}

#[test]
fn the_scene_of_the_arena_is_data() {
    let game = example_game();
    let [scene]: [Scene; 1] = game.scenes.clone().try_into().unwrap();
    assert_eq!(scene.name, "Arena");

    let placements = scene.placements.iter().map(|p| {
        let instance = p.instance.as_deref().unwrap();
        let team = p.team.as_deref().unwrap();
        (instance, &*p.controller, team, p.player, p.position)
    });
    assert_eq!(
        placements.collect::<Vec<_>>(),
        [
            (
                "player-1",
                "PlayerCharacter",
                "Player",
                Some(0),
                Some([0.0; 3])
            ),
            ("goblin-1", "Goblin", "Enemy", None, Some([5.0, 0.0, 3.0])),
            ("goblin-2", "Goblin", "Enemy", None, Some([-4.0, 0.0, 6.0])),
        ]
    );

    let [lava] = &scene.regions[..] else {
        panic!("{:?}", scene.regions);
    };
    assert_eq!(lava.name, "LavaPit");
    assert_eq!(lava.shape, Shape::Sphere { radius: 4.0 });
    assert_eq!(lava.origin, [0.0, 0.0, 10.0]);
    assert_eq!(lava.effects, [EffectId::of("LavaBurnEffect")]);

    assert_eq!(scene.spawn_points.len(), 1);
    assert_eq!(scene.spawn_points[0].name, "PlayerRespawn");
    assert_eq!(scene.spawn_points[0].position, [0.0, 0.0, -8.0]);
    assert_eq!(scene.spawn_points[0].tags, ["Spawn.Player"]);
}

#[test]
fn a_placement_has_the_rotation_of_its_document() {
    let loaded = example_changed(
        "arena_scene.yaml",
        "    instanceId: goblin-2\n",
        "    instanceId: goblin-2\n    rotation: [0, 0.5, 0, -0.5]\n",
    );
    assert_eq!(loaded.problems, []);
    let scene = &loaded.game.unwrap().scenes[0];
    let rotations: Vec<_> = scene.placements.iter().map(|p| p.rotation).collect();
    assert_eq!(rotations, [None, None, Some([0.0, 0.5, 0.0, -0.5])]);
}

/// The configuration and the placement both give tags and Base Values.
#[test]
fn a_placement_changes_only_its_own_entity() {
    let play = Play::new(&example_game());
    assert!(play.has("goblin-1", "Rank.Runt") && play.has("goblin-1", "State.Alive"));
    assert!(!play.has("goblin-2", "Rank.Runt") && play.has("goblin-2", "State.Alive"));
    assert_eq!(play.value("player-1", "AttackPower"), Some(15.0));
    assert_eq!(play.value("goblin-1", "AttackPower"), Some(10.0));
    assert_eq!(play.value("goblin-1", "Armor"), Some(5.0));
    assert_eq!(play.value("goblin-1", "Mana"), None);
}

/// There is no movement and nothing asks who is in a region yet, so this does by hand what
/// `walk-into-lava.json` gets from walking.
#[test]
fn the_effects_of_the_lava_burn_and_mark_who_is_inside() {
    let game = example_game();
    let mut play = Play::new(&game);
    let lava = &game.scenes[0].regions[0];
    let effects = lava.effects.iter().copied().chain(lava.tags);
    let mut applied = vec![];
    for effect in effects {
        let spec = kepler_ugas::EffectSpec::new(effect);
        let result = kepler_ugas::apply(&mut play.world, play.player, spec);
        applied.push(result.unwrap().handle);
    }
    assert_eq!(play.value("player-1", "Health"), Some(95.0));
    for _ in 0..190 {
        play.schedule.tick(&mut play.world).unwrap();
    }
    assert_eq!(play.value("player-1", "Health"), Some(80.0));
    assert!(play.has("player-1", "Zone.Hazard.Fire"));
    assert!(play.has("player-1", "State.Debuff.Burning"));
    for handle in applied {
        assert!(kepler_ugas::remove(&mut play.world, play.player, handle).unwrap());
    }
    assert!(!play.has("player-1", "Zone.Hazard.Fire"));
    assert!(!play.has("player-1", "State.Debuff.Burning"));
}

#[test]
fn the_order_of_the_files_changes_nothing() {
    let reports = example();
    let first = load(reports.clone());
    let expected = format!("{first:?}");
    let mut other = reports;
    for turn in 0..other.len() {
        other.rotate_left(1);
        if turn % 2 == 0 {
            other.reverse();
        }
        assert_eq!(format!("{:?}", load(other.clone())), expected, "{turn}");
    }
    let game = first.game.unwrap();
    let names = |kind| {
        let of_kind = game.documents.iter().filter(move |d| d.kind == kind);
        of_kind.map(|d| d.name().unwrap()).collect::<Vec<_>>()
    };
    let effects = game.definitions.effects.iter().map(|e| &*e.name);
    let mut expected = names(Kind::GameplayEffect);
    // The four of the specification's example.
    assert!(expected.is_sorted() && expected.len() == 4, "{expected:?}");
    expected.push("Arena#/regions/0/grantedTags");
    assert_eq!(effects.collect::<Vec<_>>(), expected);
}

/// What the engine doesn't do yet in the arena is told, and the game still loads.
#[test]
fn the_arena_has_notes_for_what_changes_nothing_yet() {
    let loaded = load(example());
    assert!(loaded.game.is_some() && !loaded.more);
    let notes: Vec<_> = loaded
        .notes
        .iter()
        .map(|n| (&*n.source, n.document, &*n.path))
        .collect();
    assert_eq!(
        notes,
        [
            ("arena_controllers.yaml", 0, "/replicationMode"),
            ("arena_controllers.yaml", 0, "/ownerActor"),
            ("arena_controllers.yaml", 0, "/avatarActor"),
            ("arena_controllers.yaml", 1, "/replicationMode"),
            ("arena_controllers.yaml", 1, "/ownerActor"),
            ("fireball_ability.yaml", 0, "/tasks/0/params"),
            ("fireball_ability.yaml", 0, "/tasks/2/params"),
            (
                "spellcasting_attribute_set.yaml",
                0,
                "/attributes/0/replicationMode"
            ),
            (
                "vital_stats_attribute_set.yaml",
                0,
                "/attributes/0/replicationMode"
            ),
            (
                "vital_stats_attribute_set.yaml",
                0,
                "/attributes/1/replicationMode"
            ),
        ]
    );
    assert!(loaded.notes.iter().all(|n| n.rule == "unsupported"));
}

#[test]
fn a_wrong_name_is_told_with_a_suggestion() {
    for (file, from, to, path, message) in [
        (
            "fireball_ability.yaml",
            "cost: ManaCostEffect_25",
            "cost: ManaCostEfect_25",
            "/cost",
            "`ManaCostEfect_25` isn't an effect in any document: did you mean `ManaCostEffect_25`?",
        ),
        (
            "fireball_ability.yaml",
            "effectClass: SimpleDamageEffect",
            "effectClass: DamageByLevel",
            "/tasks/3/params/effectClass",
            "`DamageByLevel` is a curve, and this has to be an effect",
        ),
        (
            "damage_effect.yaml",
            "attribute: Health",
            "attribute: health",
            "/modifiers/0/attribute",
            "`health` isn't an attribute in any document: did you mean `Health`?",
        ),
        (
            "damage_effect.yaml",
            "attribute: Health",
            "attribute: CombatStatsSet.Health",
            "/modifiers/0/attribute",
            "the set `CombatStatsSet` has no attribute `Health`: it is in `VitalStatsSet`",
        ),
        (
            "damage_effect.yaml",
            "curve: DamageByLevel",
            "curve: Nonsense",
            "/modifiers/0/magnitude/curve",
            "`Nonsense` isn't a curve in any document",
        ),
        (
            "arena_scene.yaml",
            "controller: Goblin",
            "controller: Gobling",
            "/placements/1/controller",
            "`Gobling` isn't a controller in any document: did you mean `Goblin`?",
        ),
        (
            "arena_scene.yaml",
            "- Rank.Runt",
            "- Rank.Rant",
            "/placements/1/startupTags/0",
            "`Rank.Rant` isn't a tag in any document: did you mean `Rank.Runt`?",
        ),
        (
            "arena_scene.yaml",
            "Health: 60",
            "Mana: 60",
            "/placements/1/attributeOverrides/Mana",
            "the controller `Goblin` has no attribute `Mana`",
        ),
        (
            "arena_scene.yaml",
            "Health: 60",
            "Helth: 60",
            "/placements/1/attributeOverrides/Helth",
            "`Helth` isn't an attribute in any document: did you mean `Health`?",
        ),
        (
            "arena_controllers.yaml",
            "name: AttackPower",
            "name: Health",
            "/attributeSets/2/attributes/0/name",
            "the set `CombatStatsSet` has no attribute `Health`",
        ),
        (
            "arena_controllers.yaml",
            "inputId: Fire",
            "inputId: Fier",
            "/abilities/0/inputId",
            "`Fier` isn't an input action in any document",
        ),
        (
            "onfoot_pc_mapping.yaml",
            "- MouseSensitivity",
            "- MouseSensitivty",
            "/bindings/4/modifiers/0",
            "`MouseSensitivty` isn't an input modifier in any document: did you mean `MouseSensitivity`?",
        ),
    ] {
        let loaded = example_changed(file, from, to);
        assert!(loaded.game.is_none(), "{to}");
        assert_eq!(found(&loaded.problems), [(file, "reference", path)], "{to}");
        assert_eq!(messages(&loaded.problems), [message]);
    }
}

#[test]
fn paths_are_those_that_the_author_wrote() {
    let loaded = load_texts(&[(
        "a.yaml",
        "kind: Controller
name: Hero
attributeSets: [Vitals]
abilities: [Heal]
---
kind: Ability
name: Bless
effects: [GE_One, {effect: GE_Two, target: Target}]
---
kind: Effect
name: GE_Slow
modifiers:
  - {attribute: Stats.Speed, op: multiply, magnitude: {type: SetByCaller, dataTag: Slow}}
",
    )]);
    let paths: Vec<_> = loaded
        .problems
        .iter()
        .map(|p| (p.document, p.rule, p.path.as_str()))
        .collect();
    assert_eq!(
        paths,
        [
            (0, "reference", "/attributeSets/0"),
            (0, "reference", "/abilities/0"),
            (1, "reference", "/effects/0"),
            (1, "reference", "/effects/1/effect"),
            (2, "reference", "/modifiers/0/attribute"),
            (2, "reference", "/modifiers/0/magnitude/dataTag"),
            (2, "unsupported", "/modifiers/0/magnitude/type"),
        ]
    );
    let messages = messages(&loaded.problems);
    assert_eq!(
        messages[4],
        "`Stats.Speed` isn't an attribute in any document"
    );
    assert_eq!(
        messages[5],
        "no document registers tags: add a `TagRegistry`"
    );
}

#[test]
fn a_name_belongs_to_one_document() {
    let text = "kind: Effect\nname: LavaBurnEffect\n---\nkind: AttributeSet\nname: Other\nattributes: [{name: Mana, defaultBaseValue: 1}]\n---\nkind: TagRegistry\ntags: [State.Dead]\n";
    let loaded = example_with("z.yaml", text);
    assert_eq!(
        found(&loaded.problems),
        [
            ("z.yaml", "duplicate", "/name"),
            ("z.yaml", "duplicate", "/attributes/0/name"),
            ("z.yaml", "duplicate", "/tags/0"),
        ]
    );
    assert_eq!(
        loaded.problems[0].message,
        "`LavaBurnEffect` is already an effect in lava_burn_effect.yaml: rename one of them"
    );
}

/// The other documents use what a broken one defines. That is no second problem.
#[test]
fn a_broken_document_gives_only_its_own_problems() {
    let file = "vital_stats_attribute_set.yaml";
    let loaded = example_changed(file, "category: Resource", "category: 7\n    colour: red");
    let problems = [
        (file, "type", "/attributes/1/category"),
        (file, "additionalProperties", "/attributes/1"),
    ];
    let mut seen = found(&loaded.problems);
    seen.sort_unstable();
    let mut expected = problems.to_vec();
    expected.sort_unstable();
    assert_eq!(seen, expected);
    assert!(loaded.game.is_none());

    // Nobody knows what this one defines.
    let loaded = example_changed(file, "name: VitalStatsSet", "name: [");
    assert_eq!(loaded.problems.len(), 1, "{:?}", loaded.problems);
    assert_eq!(loaded.problems[0].rule, "syntax");
    assert!(loaded.game.is_none());
}

#[test]
fn what_the_engine_cannot_do_is_an_error() {
    let effect = |rest: &str| format!("kind: Effect\nname: GE_X\n{rest}\n");
    let ability = |rest: &str| format!("kind: Ability\nname: GA_X\n{rest}\n");
    let controller = |rest: &str| format!("kind: Controller\nname: GC_X\n{rest}\n");
    let scene = |rest: &str| format!("kind: Scene\nname: X\n{rest}\n");
    let goblin = |rest: &str| scene(&format!("placements: [{{controller: Goblin, {rest}}}]"));
    let region = |rest: &str| {
        scene(&format!(
            "placements: []\nregions: [{{name: R, origin: [0, 0, 0], {rest}}}]"
        ))
    };
    let lava = "appliedEffects: [LavaBurnEffect]";
    let magnitude = |m: &str| {
        effect(&format!(
            "modifiers: [{{attribute: Health, operation: Add, magnitude: {{{m}}}}}]"
        ))
    };
    for (text, path) in [
        (
            effect("executions: [{calculatorClass: Roll}]"),
            "/executions",
        ),
        (effect("area: {shape: Sphere, radius: 3}"), "/area"),
        (effect("maxInstances: 5000000000"), "/maxInstances"),
        (effect("duration: 5\nperiod: 0.00001"), "/period"),
        (effect("durationPolicy: Instant\nperiod: 1"), ""),
        (effect("durationPolicy: Infinite\nduration: 5"), "/duration"),
        (
            magnitude("type: AttributeBased, backingAttribute: Health"),
            "/modifiers/0/magnitude/type",
        ),
        (
            magnitude("type: ScalableFloat, value: 1, coefficient: 2"),
            "/modifiers/0/magnitude/coefficient",
        ),
        (ability("instancing: Multiple"), "/instancing"),
        (
            ability("asyncValidation: {required: true}"),
            "/asyncValidation/required",
        ),
        (
            ability("tasks: [{type: WaitTagAdded, params: {tag: State.Dead}}]"),
            "/tasks/0/type",
        ),
        (
            controller("attributeSets: [VitalStatsSet]\nstartupEffects: [LavaBurnEffect]"),
            "/startupEffects",
        ),
        (scene("placements: []\nextends: [Arena]"), "/extends"),
        (goblin("enabled: false"), "/placements/0/enabled"),
        (
            goblin("startupEffects: [LavaBurnEffect]"),
            "/placements/0/startupEffects",
        ),
        (
            region(&format!(
                "shape: Capsule, radius: 1, p0: [0, 0, 0], p1: [0, 1, 0], {lava}"
            )),
            "/regions/0/shape",
        ),
        (
            region(&format!(
                "shape: Box, halfExtents: [1, 1, 1], orientation: [0, 0, 0, 1], {lava}"
            )),
            "/regions/0/orientation",
        ),
    ] {
        let loaded = example_with("x.yaml", &text);
        assert!(loaded.game.is_none(), "{text}");
        let problems: Vec<_> = loaded
            .problems
            .iter()
            .map(|p| (&*p.source, &*p.path))
            .collect();
        assert!(
            problems.contains(&("x.yaml", path)),
            "{text}: {:?}",
            loaded.problems
        );
        let rules = ["unsupported", "limit"];
        assert!(
            loaded.problems.iter().all(|p| rules.contains(&p.rule)),
            "{text}"
        );
    }
}

#[test]
fn rules_between_documents() {
    let ability = |rest: &str| format!("kind: Ability\nname: GA_X\n{rest}\n");
    let placements = |rest: &str| format!("kind: Scene\nname: X\nplacements: [{rest}]\n");
    for (text, rule, path) in [
        (ability("cost: LavaBurnEffect"), "reference", "/cost"),
        (ability("cooldown: LavaBurnEffect"), "reference", "/cooldown"),
        (
            placements("{controller: Goblin, instanceId: a}, {controller: Goblin, instanceId: a}"),
            "duplicate",
            "/placements/1/instanceId",
        ),
        (
            placements("{controller: Goblin, playerIndex: 0}, {controller: Goblin, playerIndex: 0}"),
            "duplicate",
            "/placements/1/playerIndex",
        ),
        (
            "kind: Controller\nname: GC_X\nattributeSets: [VitalStatsSet, VitalStatsSet]\n".into(),
            "duplicate",
            "/attributeSets/1",
        ),
        (
            "kind: Controller\nname: GC_X\nattributeSets: [Need]\n---\nkind: AttributeSet\nname: Need\ndependencies: [VitalStatsSet]\nattributes: []\n".into(),
            "reference",
            "/attributeSets/0",
        ),
        (
            "kind: Controller\nname: GC_X\nattributeSets: [{attributes: []}]\n".into(),
            "required",
            "/attributeSets/0",
        ),
        (
            "kind: Controller\nname: GC_X\nattributeSets: [{name: VitalStatsSet, attributes: [{baseValue: 1}]}]\n".into(),
            "required",
            "/attributeSets/0/attributes/0",
        ),
        (
            "kind: Controller\nname: GC_X\nattributeSets: [{name: VitalStatsSet, attributes: [{name: Health}, {name: Health}]}]\n".into(),
            "duplicate",
            "/attributeSets/0/attributes/1/name",
        ),
        (
            ability("cost: GE_X\n---\nkind: Effect\nname: GE_X\nremoveEffectsWithTags: [State.Debuff]"),
            "reference",
            "/cost",
        ),
    ] {
        let loaded = example_with("x.yaml", &text);
        assert_eq!(found(&loaded.problems), [("x.yaml", rule, path)], "{text}");
        assert!(loaded.game.is_none());
    }
}

/// Everything that is wrong comes at once, also from the engine's own checks.
#[test]
fn one_load_tells_all_problems() {
    let loaded = example_with(
        "x.yaml",
        "kind: Effect
name: GE_A
duration: 5
period: 0.00001
---
kind: Effect
name: GE_B
duration: 5
period: 0.00001
grantedTags: [State.Dea]
---
kind: Effect
name: GE_C
duration: soon
",
    );
    let problems: Vec<_> = loaded
        .problems
        .iter()
        .map(|p| (p.document, p.rule))
        .collect();
    assert_eq!(
        problems,
        [
            (0, "unsupported"),
            (1, "reference"),
            (1, "unsupported"),
            (2, "type")
        ]
    );
}

#[test]
fn the_number_of_problems_between_documents_is_bounded() {
    let mut text = String::from("kind: Effect\nname: GE_X\neffectTags:\n");
    for i in 0..5000 {
        text += &format!("  - Nothing.T{i}\n");
    }
    let loaded = example_with("x.yaml", &text);
    assert_eq!(loaded.problems.len(), kepler_content::MAX_PROBLEMS);
    assert!(loaded.more && loaded.game.is_none());
}

/// `count` wrong tags, each in the same document.
fn wrong_tags(name: &str, count: usize) -> String {
    let tags = (0..count).map(|i| format!("Wrong.Name.Number{i:05}, "));
    let tags: String = tags.collect();
    format!("kind: Effect\nname: {name}\neffectTags: [{tags}]\n")
}

/// The limit is for all documents together, and one problem more than fits is always told.
#[test]
fn a_full_report_says_whether_there_is_more() {
    for (counts, more) in [
        ([100, 0], false),
        ([60, 40], false),
        ([101, 0], true),
        ([100, 1], true),
        ([60, 41], true),
    ] {
        let texts = counts.map(|count| wrong_tags(&format!("GE_{count}"), count));
        let tags = "kind: TagRegistry\ntags: [State.Dead]\n";
        let loaded = load_texts(&[("a", &texts[0]), ("b", &texts[1]), ("tags", tags)]);
        assert_eq!(
            (loaded.problems.len(), loaded.more),
            (100, more),
            "{counts:?}"
        );
    }
}

/// A suggestion needs a look at each name that there is. For each wrong name of these documents that
/// takes minutes, and only the first hundred get into the report.
#[test]
fn a_full_report_stops_the_search_for_suggestions() {
    let tags = (0..3000).map(|i| format!("  - Right.Name.Number{i:05}\n"));
    let tags = String::from("kind: TagRegistry\ntags:\n") + &tags.collect::<String>();
    let (a, b) = (wrong_tags("GE_A", 20_000), wrong_tags("GE_B", 20_000));
    let start = std::time::Instant::now();
    let loaded = load_texts(&[("a", &a), ("b", &b), ("tags", &tags)]);
    assert_eq!((loaded.problems.len(), loaded.more), (100, true));
    let time = start.elapsed();
    assert!(time.as_secs() < 30, "{time:?}");
}

/// Few documents can ask for gigabytes of copies.
#[test]
fn the_copies_of_a_game_have_a_limit() {
    let long = "N".repeat(1 << 20);
    let set = format!(
        "kind: AttributeSet\nname: Big\nattributes: [{{name: {long}, defaultBaseValue: 1}}]\n"
    );
    let controller = "kind: Controller\nname: Hero\nattributeSets: [Big]\n";
    let scene = |name: &str, rest: &str| format!("kind: Scene\nname: {name}\n{rest}\n");
    let placements = |count: usize, own: &str| {
        let list = format!("{{controller: Hero{own}}}, ").repeat(count);
        scene("X", &format!("placements: [{list}]"))
    };
    let load = |controller: &str, scene: &str| {
        load_texts(&[("set", &set), ("controller", controller), ("scene", scene)])
    };

    let own = ", team: Red";
    assert_eq!(load(controller, &placements(5, own)).problems, []);
    // Without anything of its own, a placement needs no copy.
    assert_eq!(load(controller, &placements(300, "")).problems, []);

    let controllers = (0..300).map(|i| controller.replace("Hero", &format!("Hero{i}")));
    let controllers = controllers.chain([controller.to_owned()]);
    let controllers = controllers.collect::<Vec<_>>().join("---\n");
    let team = format!("{controller}team: {long}\n");
    let region =
        "shape: Sphere, radius: 1, origin: [0, 0, 0], appliedEffects: [GE_X], grantedTags: [A]";
    let regions = (0..300).map(|i| format!("{{name: R{i}, {region}}}, "));
    let regions = format!("placements: []\nregions: [{}]", regions.collect::<String>());
    let regions = scene(&long, &regions)
        + "---\nkind: TagRegistry\ntags: [A]\n---\nkind: Effect\nname: GE_X\n";
    for (controller, scene, source, path) in [
        (controller, placements(300, own), "scene", "/placements/"),
        (&team, placements(300, ""), "scene", "/placements/"),
        (
            &controllers,
            placements(1, ""),
            "controller",
            "/attributeSets/0",
        ),
        (controller, regions, "scene", "/regions/"),
    ] {
        let loaded = load(controller, &scene);
        assert!(loaded.game.is_none());
        let [problem] = &loaded.problems[..] else {
            panic!("{path}: {} problems", loaded.problems.len());
        };
        assert_eq!((&*problem.source, problem.rule), (source, "limit"));
        assert!(problem.path.starts_with(path), "{}", problem.path);
        assert!(problem.message.starts_with("the game holds too much data"));
    }
}

/// Many problems can be about one long name.
#[test]
fn a_message_has_only_the_start_of_a_long_name() {
    let long = "N".repeat(1000);
    let text = format!(
        "kind: AttributeSet
name: {long}
dependencies: [{long}2]
attributes: []
---
kind: AttributeSet
name: {long}2
attributes: [{{name: A, defaultBaseValue: 1}}]
---
kind: Controller
name: {long}
attributeSets: [{{name: {long}, attributes: [{{name: A}}]}}]
---
kind: Scene
name: X
placements: [{{controller: {long}, attributeOverrides: {{A: 1}}}}]
"
    );
    let loaded = load_texts(&[("a", &text)]);
    let documents: Vec<_> = loaded.problems.iter().map(|p| p.document).collect();
    assert_eq!(documents, [2, 2, 3], "{:?}", loaded.problems);
    assert!(loaded.problems.iter().all(|p| p.message.len() < 200));
}

/// A tag stands for its parents too. Millions of them would take hours.
#[test]
fn a_tag_has_a_longest_length() {
    let tag = vec!["A"; 1_000_000].join(".");
    let loaded = example_with(
        "x.yaml",
        &format!("kind: Effect\nname: GE_X\neffectTags: [{tag}]\n"),
    );
    assert_eq!(
        found(&loaded.problems),
        [("x.yaml", "limit", "/effectTags/0")]
    );
}

#[test]
fn a_save_is_left_out_with_a_note() {
    let loaded = example_with(
        "save.json",
        "{kind: WorldSave, version: 1, scene: Arena, time: 0, instances: []}",
    );
    assert_eq!(loaded.problems, []);
    let mut notes = loaded.notes.iter();
    assert!(notes.any(|n| n.source == "save.json" && n.rule == "unsupported"));
    assert!(loaded.game.is_some());
}

/// The specification's own checker finds nothing wrong in these. So all that is left to say is what
/// the engine can't do yet.
#[test]
fn the_names_of_the_genre_packs_are_right() {
    let gates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../gates/ugas");
    let mut packs = 0;
    for pack in std::fs::read_dir(gates.join("genres")).unwrap() {
        let loaded = load_folder(&pack.unwrap().path()).unwrap();
        let other = loaded.problems.iter().filter(|p| p.rule != "unsupported");
        assert_eq!(other.collect::<Vec<_>>(), Vec::<&Problem>::new());
        packs += 1;
    }
    assert_eq!(packs, 10);
}

/// The fields that the arena doesn't use. A mistake here would be silent: both sides are valid.
#[test]
fn every_field_reaches_the_engine() {
    let loaded = example_with(
        "x.yaml",
        "kind: Effect
name: GE_X
duration: {type: ScalableFloat, curve: DamageByLevel}
period: 2
executionPolicy: RunInSequence
maxInstances: 3
overflowPolicy: ReplaceOldest
priority: -4
modifiers:
  - {attribute: Health, operation: Multiply, magnitude: 2, channel: Gear}
  - {attribute: Health, operation: AddPost, magnitude: 3}
  - {attribute: Health, operation: Override, magnitude: 4}
effectTags: [DamageType.Fire]
applicationRequiredTags: [State.Alive]
applicationBlockedTags: [State.Dead]
removeEffectsWithTags: [State.Debuff]
expirationEffects: [LavaBurnEffect]
grantedAbilities: [{abilityClass: GA_X, level: 2, inputId: Aim}]
gameplayCues: [GameplayCue.Character.Damage]
---
kind: Ability
name: GA_X
blockAbilitiesWithTags: [Ability.Offensive]
cancelAbilitiesWithTags: [Ability.Magic]
maxRange: 7
target: Allied
tasks:
  - {type: ApplyEffectToOwner, params: {effectClass: GE_X}}
  - {type: RemoveEffectFromOwner, params: {effectClass: GE_X}}
  - {type: ApplyEffectToTarget, params: {effectClass: GE_X}}
",
    );
    assert_eq!(loaded.problems, []);
    let definitions = loaded.game.unwrap().definitions;
    assert_eq!(definitions.inputs, ["Aim", "Fire"]);

    let effect = definitions.effects.iter().find(|e| e.name == "GE_X");
    let modifier = |operation, value, channel: Option<&str>| Modifier {
        attribute: AttributeId::of("Health"),
        operation,
        magnitude: Magnitude::Value(value),
        channel: channel.map(str::to_owned),
    };
    let expected = EffectDef {
        name: "GE_X".into(),
        duration: Duration::HasDuration(Magnitude::Curve {
            curve: CurveId::of("DamageByLevel"),
            factor: 1.0,
        }),
        period: Some(Period {
            seconds: 2.0,
            execute_on_application: false,
        }),
        modifiers: vec![
            modifier(Operation::Multiply, 2.0, Some("Gear")),
            modifier(Operation::AddPost, 3.0, None),
            modifier(Operation::Override, 4.0, None),
        ],
        granted_abilities: vec![AbilityGrant {
            ability: AbilityId::of("GA_X"),
            level: 2.try_into().unwrap(),
            input: Some(InputId::of("Aim")),
        }],
        effect_tags: vec![Tag::new("DamageType.Fire")],
        required_tags: vec![TagId::of("State.Alive")],
        blocked_tags: vec![TagId::of("State.Dead")],
        execution_policy: ExecutionPolicy::RunInSequence,
        max_instances: Some(3),
        overflow_policy: OverflowPolicy::ReplaceOldest,
        priority: -4,
        cues: vec![Tag::new("GameplayCue.Character.Damage")],
        remove_effects_with: vec![TagId::of("State.Debuff")],
        expiration_effects: vec![EffectId::of("LavaBurnEffect")],
        ..EffectDef::default()
    };
    // An `EffectDef` can hold code, so it can't be compared itself.
    assert_eq!(format!("{:?}", effect.unwrap()), format!("{expected:?}"));

    let ability = definitions.abilities.iter().find(|a| a.name == "GA_X");
    let effect = EffectId::of("GE_X");
    let expected = AbilityDef {
        name: "GA_X".into(),
        block_abilities_with: vec![TagId::of("Ability.Offensive")],
        cancel_abilities_with: vec![TagId::of("Ability.Magic")],
        max_range: Some(7.0),
        target: Some(Affiliation::Allied),
        tasks: vec![
            Task::ApplyEffectToOwner(effect),
            Task::RemoveEffectFromOwner(effect),
            Task::ApplyEffectToTarget {
                effect,
                max_range: None,
                affiliation: None,
                require: vec![],
                exclude: vec![],
            },
        ],
        ..AbilityDef::default()
    };
    assert_eq!(ability, Some(&expected));
}

/// UGAS §10.8: a target can need tags, and may not have others.
#[test]
fn a_target_is_filtered_by_its_tags() {
    let params = "{effectClass: GE_X, maxRange: 4, affiliation: Hostile, requireTags: [State.Alive], excludeTags: [State.Dead, State.Casting]}";
    let text = format!(
        "kind: Effect\nname: GE_X\n---\nkind: Ability\nname: GA_X\ntasks: [{{type: ApplyEffectToTarget, params: {params}}}]\n"
    );
    let definitions = example_with("x.yaml", &text).game.unwrap().definitions;
    let ability = definitions.abilities.iter().find(|a| a.name == "GA_X");
    let expected = Task::ApplyEffectToTarget {
        effect: EffectId::of("GE_X"),
        max_range: Some(4.0),
        affiliation: Some(Affiliation::Hostile),
        require: vec![TagId::of("State.Alive")],
        exclude: vec![TagId::of("State.Dead"), TagId::of("State.Casting")],
    };
    assert_eq!(ability.unwrap().tasks, [expected]);
}

#[test]
fn a_region_can_be_a_box() {
    let region = "{name: Block, shape: Box, origin: [1, 2, 3], halfExtents: [4, 5, 6], appliedEffects: [LavaBurnEffect]}";
    let text = format!("kind: Scene\nname: X\nplacements: []\nregions: [{region}]\n");
    let game = example_with("x.yaml", &text).game.unwrap();
    let scene = game.scenes.iter().find(|scene| scene.name == "X").unwrap();
    let half_extents = [4.0, 5.0, 6.0];
    assert_eq!(scene.regions[0].shape, Shape::Box { half_extents });
    assert_eq!(scene.regions[0].origin, [1.0, 2.0, 3.0]);
    assert_eq!(scene.regions[0].tags, None);
    assert_eq!(scene.regions[0].require_tags, []);
    assert_eq!(scene.regions[0].exclude_tags, []);
}

#[test]
fn a_region_keeps_its_filter() {
    let filter = "filter: {requireTags: [State.Alive, State.Debuff], excludeTags: [State.Dead]}";
    let region = format!(
        "{{name: Pit, shape: Sphere, origin: [0, 0, 0], radius: 2, appliedEffects: [LavaBurnEffect], {filter}}}"
    );
    let text = format!("kind: Scene\nname: X\nplacements: []\nregions: [{region}]\n");
    let loaded = example_with("x.yaml", &text);
    assert_eq!(loaded.problems, []);
    let game = loaded.game.unwrap();
    let scene = game.scenes.iter().find(|scene| scene.name == "X").unwrap();
    let ids = |names: &[&str]| names.iter().map(|n| TagId::of(n)).collect::<Vec<_>>();
    assert_eq!(
        scene.regions[0].require_tags,
        ids(&["State.Alive", "State.Debuff"])
    );
    assert_eq!(scene.regions[0].exclude_tags, ids(&["State.Dead"]));
}

#[test]
fn tasks_inside_a_task_are_checked_too() {
    let inner = "{type: WaitTagAdded, params: {tag: State.Ded}}";
    let any = format!("{{type: WaitAny, params: {{tasks: [{inner}]}}}}");
    let text = format!("kind: Ability\nname: GA_X\ntasks: [{any}]\n");
    let loaded = example_with("x.yaml", &text);
    let path = "/tasks/0/params/tasks/0/params/tag";
    assert!(found(&loaded.problems).contains(&("x.yaml", "reference", path)));
}

#[test]
fn every_choice_reaches_the_engine() {
    for (written, expected) in [
        ("Any", Affiliation::Any),
        ("Allied", Affiliation::Allied),
        ("Hostile", Affiliation::Hostile),
        ("Neutral", Affiliation::Neutral),
        ("SelfOnly", Affiliation::SelfOnly),
        ("ExcludeSelf", Affiliation::ExcludeSelf),
    ] {
        let text = format!("kind: Ability\nname: GA_X\ntarget: {written}\n");
        let game = example_with("x.yaml", &text).game.unwrap();
        let mut abilities = game.definitions.abilities.iter();
        let ability = abilities.find(|a| a.name == "GA_X").unwrap();
        assert_eq!(ability.target, Some(expected));
    }
    for (written, expected) in [
        ("Reject", OverflowPolicy::Reject),
        ("RefreshDuration", OverflowPolicy::RefreshDuration),
        ("ReplaceOldest", OverflowPolicy::ReplaceOldest),
    ] {
        let text =
            format!("kind: Effect\nname: GE_X\nmaxInstances: 1\noverflowPolicy: {written}\n");
        let game = example_with("x.yaml", &text).game.unwrap();
        let mut effects = game.definitions.effects.iter();
        let effect = effects.find(|e| e.name == "GE_X").unwrap();
        assert_eq!(effect.overflow_policy, expected);
    }
    for (written, expected) in [
        ("RunInParallel", ExecutionPolicy::RunInParallel),
        ("RunInSequence", ExecutionPolicy::RunInSequence),
        ("RunInMerge", ExecutionPolicy::RunInMerge),
    ] {
        let text = format!("kind: Effect\nname: GE_X\nexecutionPolicy: {written}\n");
        let game = example_with("x.yaml", &text).game.unwrap();
        let mut effects = game.definitions.effects.iter();
        let effect = effects.find(|e| e.name == "GE_X").unwrap();
        assert_eq!(effect.execution_policy, expected);
    }
}

/// Only the engine sees this one: a document has the name that the tags of a region get.
#[test]
fn the_engine_has_the_last_word() {
    let loaded = example_with(
        "x.yaml",
        "kind: Effect\nname: 'Arena#/regions/0/grantedTags'\n",
    );
    assert!(loaded.game.is_none());
    assert_eq!(
        loaded.problems[0].to_string(),
        "the whole game: Kepler can't run `Arena#/regions/0/grantedTags`: two definitions have this name"
    );
}
