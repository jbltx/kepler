//! `kepler hub player`: plays arena for the hub.
//!
//! This is the one place where the hub and a game meet. The hub is a library that knows no game, and
//! arena knows nothing of agents, so neither has to depend on the other. The program that has both is
//! this one, and the hub starts it a second time for the games.

use std::{
    collections::{BTreeMap, BTreeSet},
    env, io,
    process::Command,
    sync::Arc,
    time::Duration,
};

use kepler_arena::{Arena, Keys, Setup};
use kepler_content::{Format, Kind, Value as Node, check, load};
use kepler_hub::{Game, Load, Playtests, World, serve_playtests};
use kepler_protocol::{InputValue, Pattern, Seed, StateHash};
use kepler_replay::Game as _;
use kepler_ugas::TagId;
use serde_json::{Map, Value, json};

/// Where a project has the documents of its game, as `games/arena` does.
const DOCUMENTS: &str = "entities/**";
/// And its playtests.
const SCRIPTS: &str = "playtests/**";
/// The scene that they play. A script doesn't name one, and arena has only this one.
const SCENE: &str = "Arena";
/// The most seconds of one playtest.
const LONGEST: Duration = Duration::from_secs(30);

/// How `kepler hub serve` plays the game of its project.
pub fn playtests() -> Result<Playtests, String> {
    Ok(Playtests {
        documents: Pattern::parse(DOCUMENTS).map_err(|e| e.to_string())?,
        scripts: Pattern::parse(SCRIPTS).map_err(|e| e.to_string())?,
        scene: SCENE.into(),
        program: Arc::new(|| {
            let mut command = Command::new(env::current_exe()?);
            command.args(["hub", "player"]);
            Ok(command)
        }),
        scenes: Arc::new(scenes_in),
        longest: LONGEST,
    })
}

/// The valid scenes in a document, by their names.
fn scenes_in(name: &str, text: &str) -> Vec<String> {
    let Some(format) = Format::of(name) else {
        return vec![];
    };
    let report = check(name, text, format);
    let scenes = report
        .documents
        .iter()
        .filter(|doc| doc.kind == Kind::Scene);
    scenes
        .filter_map(|doc| doc.name().map(Into::into))
        .collect()
}

pub fn run() -> io::Result<()> {
    serve_playtests(&Loader)
}

struct Loader;

/// Documents that arena can run. To load them is the slow part. A game at tick 0 follows from this and
/// a seed so fast that a stored state of one would save nothing.
struct Loaded {
    setup: Arc<Setup>,
    names: Arc<Names>,
}

/// What a script can name. Arena itself does nothing for a name that it doesn't know, and a typo in a
/// script must not look like a result.
struct Names {
    /// Of all actions, also of those that do nothing yet.
    inputs: BTreeSet<String>,
    /// With those that hold others, such as `State` for `State.Dead`.
    tags: BTreeSet<String>,
}

impl Load for Loader {
    type World = Loaded;

    fn load(
        &self,
        scene: &str,
        documents: &BTreeMap<String, String>,
    ) -> Result<Loaded, Vec<String>> {
        let reports = documents
            .iter()
            // The hub gives only documents whose format has a name.
            .map(|(name, text)| check(name, text, Format::of(name).unwrap_or(Format::Yaml)));
        let loaded = load(reports.collect());
        let mut names = Names {
            inputs: BTreeSet::new(),
            tags: BTreeSet::new(),
        };
        for document in loaded.game.iter().flat_map(|game| &game.documents) {
            match document.kind {
                Kind::InputMapping => texts(&document.value, "input", &mut names.inputs),
                Kind::GameplayTag => texts(&document.value, "tag", &mut names.tags),
                _ => {}
            }
        }
        for tag in names.tags.clone() {
            let ends = tag.match_indices('.').map(|(end, _)| tag[..end].to_owned());
            names.tags.extend(ends);
        }
        let setup = Setup::new(loaded).map_err(|refused| {
            refused
                .0
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        })?;
        if setup.scene().name != scene {
            return Err(vec![format!(
                "there is no scene `{scene}`. The game has `{}`",
                setup.scene().name
            )]);
        }
        Ok(Loaded {
            setup: Arc::new(setup),
            names: Arc::new(names),
        })
    }
}

/// Collects each text with this key.
fn texts(value: &Node, key: &str, found: &mut BTreeSet<String>) {
    for item in value.as_list().unwrap_or_default() {
        texts(item, key, found);
    }
    for (name, value) in value.as_map().iter().flat_map(|map| map.iter()) {
        match value.as_text() {
            Some(text) if name == key => {
                found.insert(text.into());
            }
            _ => texts(value, key, found),
        }
    }
}

impl World for Loaded {
    type Game = Running;

    fn start(&self, seed: Seed) -> Running {
        Running {
            arena: Arena::new(&self.setup, seed.0),
            keys: Keys::new(&self.setup),
            names: Arc::clone(&self.names),
        }
    }
}

struct Running {
    arena: Arena,
    keys: Keys,
    names: Arc<Names>,
}

impl Game for Running {
    fn set(&mut self, player: u32, input: &str, value: &InputValue) -> Result<(), String> {
        if player != 0 {
            return Err("arena has only player 0".into());
        }
        if !self.names.inputs.contains(input) {
            return Err(format!("no input mapping has `{input}`"));
        }
        let InputValue::One(value) = value else {
            return Err(format!(
                "`{input}` takes one number: 1 is down, and 0 is up"
            ));
        };
        for input in self.keys.set(input, *value != 0.0) {
            self.arena.input(&input).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn tick(&mut self) -> Result<(), String> {
        self.arena.tick().map_err(|e| e.to_string())
    }

    fn hash(&self) -> Result<StateHash, String> {
        let hash = self.arena.world().hash();
        hash.map(StateHash).map_err(|e| e.to_string())
    }

    fn observe(&self) -> Value {
        let mut all = Map::new();
        for (i, actor) in self.arena.actors().enumerate() {
            let mut seen = Map::new();
            if let Some(position) = actor.position {
                let position = [position.x, position.y, position.z];
                seen.insert("position".into(), json!(position.map(short)));
            }
            // One without a name can't be asked for more.
            let name = actor.name.map(ToOwned::to_owned);
            if let Some(name) = &name
                && let Some(view) = self.arena.view(name)
            {
                let attributes = view.attributes().map(|attribute| {
                    let value = self.arena.value(name, attribute).unwrap_or_default();
                    // JSON has no infinity.
                    let value = if value.is_finite() {
                        json!(value)
                    } else {
                        json!(value.to_string())
                    };
                    (attribute.to_owned(), value)
                });
                seen.insert("attributes".into(), Value::Object(attributes.collect()));
                let holds = |tag: &&String| view.tag_count(TagId::of(tag)) > 0;
                let tags: Vec<_> = self.names.tags.iter().filter(holds).collect();
                seen.insert("tags".into(), json!(tags));
                seen.insert("regions".into(), json!(self.arena.regions_of(name)));
            }
            let name = name.unwrap_or_else(|| format!("placements/{i}"));
            all.insert(name, Value::Object(seen));
        }
        Value::Object(all)
    }

    fn has(&self, instance: &str) -> bool {
        self.arena.entity(instance).is_some()
    }

    fn attribute(&self, instance: &str, name: &str) -> Option<f64> {
        self.arena.value(instance, name)
    }

    fn tag(&self, instance: &str, tag: &str) -> Option<bool> {
        if !self.names.tags.contains(tag) {
            return None;
        }
        // As UGAS matches tags: who holds `State.Dead` holds `State`.
        Some(self.arena.view(instance)?.all_tag_count(TagId::of(tag)) > 0)
    }
}

/// In millimetres: enough to read, and the state hash has the rest.
fn short(value: f32) -> f64 {
    // Adding zero turns -0 into 0.
    (f64::from(value) * 1000.0).round() / 1000.0 + 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scene_is_a_valid_document_of_that_kind() {
        let arena = kepler_arena::DOCUMENTS
            .iter()
            .find(|(name, _)| name.contains("scene"));
        let (name, text) = arena.expect("arena has a scene");
        assert_eq!(scenes_in(name, text), ["Arena"]);
        let two =
            "kind: Scene\nname: A\nplacements: []\n---\nkind: Scene\nname: B\nplacements: []\n";
        assert_eq!(scenes_in("a.yaml", two), ["A", "B"]);
        assert!(scenes_in("a.yaml", "kind: Curve\nname: c\n").is_empty());
        assert!(scenes_in("README.md", "kind: Scene").is_empty());
    }
}
