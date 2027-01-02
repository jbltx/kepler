//! Arena's own documents: the fireball of UGAS's playtest, played from them, and their copy of the
//! specification's example. The engine's tests of `load` run on that example itself.

use kepler_content::{Game, Kind, Value, load_folder};
use kepler_ecs::{Entity, Schedule, World};
use kepler_ugas::content::Content;
use kepler_ugas::{
    Anchor, AttributeId, InputId, NotActivated, TagId, add_controller, install, trigger, view,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn arena() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn arena_game() -> Game {
    let loaded = load_folder(&arena().join("legacy/entities")).unwrap();
    assert_eq!(loaded.problems, []);
    loaded.game.unwrap()
}

struct Play {
    world: World,
    schedule: Schedule,
    entities: BTreeMap<String, Entity>,
    player: Entity,
    /// The action of each device input.
    actions: BTreeMap<String, String>,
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
            actions: actions(game),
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

/// A small stand-in for the input step, which comes later: which key triggers which action.
fn actions(game: &Game) -> BTreeMap<String, String> {
    let mut actions = BTreeMap::new();
    let mappings = game
        .documents
        .iter()
        .filter(|d| d.kind == Kind::InputMapping);
    for mapping in mappings {
        let get = |value: &Value, key: &str| value.as_map().and_then(|m| m.get(key)).cloned();
        let list = |value: &Value, key| match get(value, key) {
            Some(Value::List(items)) => items,
            _ => vec![],
        };
        let text = |value: &Value, key| get(value, key).unwrap().as_text().unwrap().to_owned();
        for binding in list(&mapping.value, "bindings") {
            for input in list(&binding, "inputs") {
                actions.insert(text(&input, "input"), text(&binding, "action"));
            }
        }
    }
    actions
}

/// What `docs/playtest.md` of UGAS expects of the fireball, at each `observe`.
#[test]
fn the_arena_plays_cast_fireball_from_its_documents() {
    let mut play = Play::new(&arena_game());
    let script =
        std::fs::read_to_string(arena().join("legacy/playtests/cast-fireball.json")).unwrap();
    let script: serde_json::Value = serde_json::from_str(&script).unwrap();

    let mut seen = vec![];
    let mut casts = vec![];
    for step in script["steps"].as_array().unwrap() {
        if let Some(inputs) = step["set"].as_object() {
            for (input, value) in inputs {
                if value.as_f64() != Some(0.0) {
                    let action = InputId::of(&play.actions[input]);
                    let results = trigger(&mut play.world, play.player, action, None);
                    casts.extend(results.into_iter().map(|(_, result)| result));
                }
            }
        } else if let Some(seconds) = step["advance"].as_f64() {
            for _ in 0..(seconds * 60.0).round() as u32 {
                play.schedule.tick(&mut play.world).unwrap();
            }
        } else if let Some(label) = step["observe"].as_str() {
            let healths = ["player-1", "goblin-1", "goblin-2"];
            seen.push((
                label,
                play.value("player-1", "Mana").unwrap(),
                healths.map(|entity| play.value(entity, "Health").unwrap()),
                play.has("player-1", "Cooldown.Ability.Fireball"),
                play.has("player-1", "State.Casting"),
            ));
        }
    }
    assert_eq!(
        seen,
        [
            ("start", 100.0, [100.0, 60.0, 100.0], false, false),
            ("casting", 75.0, [100.0, 60.0, 100.0], true, true),
            ("hit", 75.0, [100.0, 35.0, 100.0], true, false),
            ("during-cooldown", 75.0, [100.0, 35.0, 100.0], true, false),
            ("after-cooldown", 75.0, [100.0, 35.0, 100.0], false, false),
        ]
    );
    assert_eq!(casts, [Ok(()), Err(NotActivated::OnCooldown)]);
}

/// What the arena adds to a copy of the specification: the lava's cue (#371). The specification's
/// example has none, and the arena would otherwise have to make it up.
const ADDED: &[(&str, &str)] = &[
    (
        "lava_burn_effect.yaml",
        "gameplayCues:\n  - GameplayCue.Lava.Burn\n",
    ),
    (
        "tag_registry.yaml",
        "  - tag: GameplayCue.Lava.Burn\n    description: Plays the sound of lava while somebody burns in it\n    allowMultiple: false\n\n",
    ),
];

/// The copy has to stay the one that the gates vendor, but for the version in the URLs and the
/// lines of `ADDED`. Only the files of rounds and goblins are arena's own.
#[test]
fn the_arena_is_that_of_the_specification() {
    let gates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../gates/ugas");
    let mut files = 0;
    for file in std::fs::read_dir(arena().join("legacy/entities")).unwrap() {
        let file = file.unwrap();
        let name = file.file_name().to_string_lossy().into_owned();
        if name.starts_with("rounds_") || name.starts_with("goblin_") {
            continue;
        }
        let example = gates.join("schemas/examples").join(file.file_name());
        let example = std::fs::read_to_string(example).unwrap();
        let example = example.replace("%%UGAS_VERSION%%", "v1.0.0-draft.37");
        let mut copy = std::fs::read_to_string(file.path()).unwrap();
        for (_, added) in ADDED.iter().filter(|(of, _)| *of == name) {
            assert_eq!(copy.matches(added).count(), 1, "{name} adds {added:?}");
            copy = copy.replacen(added, "", 1);
        }
        assert_eq!(copy, example);
        files += 1;
    }
    assert_eq!(files, 17);
}
