//! What a game starts from: the documents, checked and ready to run.

use crate::behavior::Behaviors;
use crate::game::{BODY, middle};
use crate::input::{self, Actions, problem};
use crate::perception::start_facing;
use kepler_content::{Document, Format, Game, Kind, Load, Problem, Scene, Value, check, load};
use kepler_math::{Transform, Vec3};
use kepler_replay::Header;
use kepler_spatial::Region;
use kepler_ugas::content::{Bound, Content, ControllerDef};
use kepler_ugas::{ControllerId, EffectId};
use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;
use xxhash_rust::xxh3::xxh3_64;

include!(concat!(env!("OUT_DIR"), "/documents.rs"));
// The screens, such as `hud.json`. `kepler-player` reads and draws them, and the game never does.
include!(concat!(env!("OUT_DIR"), "/screens.rs"));
// Post effects for the player: `post.toml`, and stages of arena's own in `stages/`.
include!(concat!(env!("OUT_DIR"), "/render.rs"));

/// Everything that is wrong with the documents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused(pub Vec<Problem>);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the documents can't be used:")?;
        self.0.iter().try_for_each(|p| write!(f, "\n{p}"))
    }
}

impl std::error::Error for Refused {}

/// Documents that arena can run. It never changes while a game runs, and each game can share it.
#[derive(Debug)]
pub struct Setup {
    pub(crate) content: Arc<Content>,
    pub(crate) scene: Scene,
    pub(crate) actions: Actions,
    /// Of `scene`, in the same order.
    pub(crate) regions: Vec<Region>,
    /// Which placement the player controls.
    pub(crate) player: usize,
    /// For each placement the largest Mana that it can have, if its documents have a number for it.
    pub(crate) most_mana: Vec<Option<f64>>,
    /// What placements do by themselves.
    pub(crate) behaviors: Behaviors,
    pub(crate) rounds: Rounds,
    /// For each placement what it has from the start, without the bounds of its attributes.
    starts: Vec<ControllerDef>,
    /// Of the registry, with those that hold others, such as `State` for `State.Dead`.
    tags: BTreeSet<String>,
    hash: u64,
    notes: Vec<Problem>,
}

impl Setup {
    /// Reads documents from memory, each with a name for messages. Texts in YAML, or in JSON if the
    /// name ends in `.json`.
    ///
    /// # Errors
    /// As [`new`](Self::new).
    pub fn from_texts(texts: &[(&str, &str)]) -> Result<Self, Refused> {
        let reports = texts
            .iter()
            .map(|(name, text)| check(name, text, Format::of(name).unwrap_or(Format::Yaml)));
        Self::new(load(reports.collect()))
    }

    /// Takes what [`kepler_content::load_folder`] read.
    ///
    /// # Errors
    /// If a document is wrong, or asks for something that arena can't do.
    pub fn new(loaded: Load) -> Result<Self, Refused> {
        let mut problems = loaded.problems;
        let mut notes = loaded.notes;
        let Some(game) = loaded.game else {
            return Err(Refused(problems));
        };
        let actions = input::read(&game, &mut problems, &mut notes);
        let Some(document) = input::only(&game, Kind::Scene, &mut problems) else {
            return Err(Refused(problems));
        };
        let scene = game.scenes[0].clone();

        for (i, placement) in scene.placements.iter().enumerate() {
            if start_facing(placement.rotation).is_none() {
                let path = format!("/placements/{i}/rotation");
                let message = "arena turns a placement along the ground, and this rotation faces \
                               straight up or down"
                    .into();
                problems.push(problem(document, &path, message));
            }
            let place = placement
                .position
                .map(|feet| BODY.check_query(at(middle(feet))));
            if let Some(Err(why)) = place {
                let path = format!("/placements/{i}/position");
                problems.push(problem(document, &path, why.to_string()));
            }
        }
        let controlled = scene.placements.iter().enumerate();
        let controlled: Vec<_> = controlled
            .filter_map(|(i, p)| p.player.map(|player| (i, player)))
            .collect();
        let player = match controlled[..] {
            [(player, 0)] => player,
            _ => {
                let message = "arena has one player: give one placement `playerIndex: 0`".into();
                problems.push(problem(document, "/placements", message));
                0
            }
        };
        let behaviors = Behaviors::read(&game, &scene, &mut problems);
        let rounds = Rounds::read(&game, &scene, &mut problems);
        let regions: Vec<Region> = scene.regions.iter().map(region).collect();
        for (i, region) in regions.iter().enumerate() {
            if let Err(why) = region.shape.check_query(region.at) {
                let path = format!("/regions/{i}");
                problems.push(problem(document, &path, why.to_string()));
            }
        }
        if !problems.is_empty() {
            return Err(Refused(problems));
        }
        let placements = scene.placements.iter();
        let most_mana = placements
            .map(|p| most_mana(&game.definitions.controllers, p.config))
            .collect();
        let placements = scene.placements.iter();
        let starts = placements
            .map(|p| start(&game.definitions.controllers, p.config))
            .collect();
        let tags = tags(&game.documents);
        let hash = hash(&game.documents);
        let content = Content::new(game.definitions).expect("`load` checked it");
        Ok(Self {
            content: Arc::new(content),
            scene,
            actions,
            regions,
            player,
            most_mana,
            behaviors,
            rounds,
            starts,
            tags,
            hash,
            notes,
        })
    }

    /// What a replay with these documents depends on. Every value in them counts, also a description.
    /// Comments, the order of keys, and how the documents are spread over files don't.
    #[must_use]
    pub fn header(&self, seed: u64) -> Header {
        Header {
            build: kepler_replay::build(),
            content: self.hash,
            scripts: 0,
            seed,
        }
    }

    /// Whether a game with the documents of `before` can go on with these. The scene, and what a
    /// controller starts with, are in the state, so a change to them would do nothing. Who sees
    /// whom is in the state too, so behaviors and the effect of perceiving can't change either.
    ///
    /// # Errors
    /// Says what such a game can't change.
    pub fn can_follow(&self, before: &Self) -> Result<(), String> {
        let fail = |what: &str| {
            Err(format!(
                "a run that goes on can't change {what}: the state has them since tick 0. Play the \
                 changed documents from the start instead"
            ))
        };
        let (now, then) = (&self.scene, &before.scene);
        if now.placements != then.placements || now.regions != then.regions {
            return fail("the placements or regions of the scene");
        }
        for (i, placement) in now.placements.iter().enumerate() {
            if self.starts[i] != before.starts[i] {
                let name = &placement.controller;
                return fail(&format!(
                    "the attributes of `{name}`, their Base Values, its abilities or its tags"
                ));
            }
        }
        if self.behaviors != before.behaviors {
            return fail(
                "what controllers do by themselves, or the effect that grants `State.Perceiving`",
            );
        }
        Ok(())
    }

    /// Whether the documents list this tag or one below it. Nobody can hold another one, so a script
    /// that names one has a typo.
    #[must_use]
    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.contains(tag)
    }

    /// The `InputMapping` document. A player can change its keys, see [`Keys::rebind`](crate::Keys::rebind).
    #[must_use]
    pub fn input_mapping(&self) -> &Value {
        self.actions
            .mapping
            .as_ref()
            .expect("`new` refuses a game without one")
    }

    /// What the documents say and the game doesn't do yet.
    #[must_use]
    pub fn notes(&self) -> &[Problem] {
        &self.notes
    }

    /// The scene, for example to draw its regions.
    #[must_use]
    pub fn scene(&self) -> &Scene {
        &self.scene
    }
}

/// The rules of a round. UGAS has no document for them, so arena finds its own documents in
/// `entities/rounds_*` by the tags that they grant.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Rounds {
    /// The effect that grants `State.Dead`. Who has no Health left gets it and goes down. Without
    /// it, nobody does.
    pub death: Option<EffectId>,
    /// How often the player can go down, from the Base Value `Lives` of the controller `Round`. It
    /// stands up again until the last time. One without that controller.
    pub lives: u32,
    /// Ticks from going down to standing up, from `RespawnSeconds` of `Round`.
    pub respawn: u64,
    /// Where the player stands up: the first spawn point of the scene with `Spawn.Player`. Without
    /// one, it doesn't.
    pub spawn: Option<[f64; 3]>,
    /// What the player gets when the round is won: the effect that grants `Round.Won`.
    pub won: Option<EffectId>,
    /// And when it is lost: the effect that grants `Round.Lost`.
    pub lost: Option<EffectId>,
}

impl Rounds {
    /// The fewest lives and the shortest wait in seconds.
    const LEAST: [f64; 2] = [1.0, 0.0];
    /// The most lives, and the longest wait: an hour.
    const MOST: [f64; 2] = [1000.0, 3600.0];

    fn read(game: &Game, scene: &Scene, problems: &mut Vec<Problem>) -> Self {
        let mut rules = Self::LEAST;
        let controllers = game.definitions.controllers.iter();
        if let Some(round) = controllers.clone().find(|c| c.name == "Round") {
            let attributes = round.attribute_sets.iter().flat_map(|s| &s.attributes);
            let names = ["Lives", "RespawnSeconds"];
            for attribute in attributes {
                let Some(i) = names.iter().position(|n| *n == attribute.name) else {
                    continue;
                };
                let value = attribute.base;
                // Lives are whole.
                let whole = i == 1 || value.fract() == 0.0;
                if whole && (Self::LEAST[i]..=Self::MOST[i]).contains(&value) {
                    rules[i] = value;
                } else {
                    let kind = ["a whole number", "a number"][i];
                    problems.push(whole_game(format!(
                        "`{}` of the controller Round is {value}, not {kind} from {} to {}",
                        names[i],
                        Self::LEAST[i],
                        Self::MOST[i]
                    )));
                }
            }
        }
        let spawn = scene.spawn_points.iter();
        let mut spawn = spawn.filter(|p| p.tags.iter().any(|t| t == "Spawn.Player"));
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "checked above"
        )]
        Self {
            death: granting(game, "State.Dead", problems),
            won: granting(game, "Round.Won", problems),
            lost: granting(game, "Round.Lost", problems),
            lives: rules[0] as u32,
            respawn: (rules[1] * 60.0).round() as u64,
            spawn: spawn.next().map(|p| p.position),
        }
    }
}

fn whole_game(message: String) -> Problem {
    Problem {
        source: "the whole game".into(),
        document: 0,
        path: String::new(),
        rule: "unsupported",
        message,
    }
}

/// The one effect that grants a tag. Two would leave arena to guess.
fn granting(game: &Game, tag: &str, problems: &mut Vec<Problem>) -> Option<EffectId> {
    let effects = game.definitions.effects.iter();
    let found: Vec<_> = effects
        .filter(|e| e.granted_tags.iter().any(|t| t.name() == tag))
        .map(|e| &e.name[..])
        .collect();
    match found[..] {
        [] => None,
        [name] => Some(EffectId::of(name)),
        _ => {
            problems.push(whole_game(format!(
                "arena applies the one effect that grants `{tag}`, and {} do",
                found.join(", ")
            )));
            None
        }
    }
}

fn start(controllers: &[ControllerDef], config: ControllerId) -> ControllerDef {
    let mut controllers = controllers.iter();
    let controller = controllers.find(|c| ControllerId::of(&c.name) == config);
    let mut controller = controller.expect("`load` checked it").clone();
    let sets = controller.attribute_sets.iter_mut();
    for attribute in sets.flat_map(|set| &mut set.attributes) {
        (attribute.min, attribute.max) = (None, None);
    }
    controller
}

fn tags(documents: &[Document]) -> BTreeSet<String> {
    let registries = documents.iter().filter(|d| d.kind == Kind::GameplayTag);
    let mut found = BTreeSet::new();
    for registry in registries {
        texts(&registry.value, "tag", &mut found);
    }
    for tag in found.clone() {
        let ends = tag.match_indices('.').map(|(end, _)| tag[..end].to_owned());
        found.extend(ends);
    }
    found
}

/// Collects each text with this key.
fn texts(value: &Value, key: &str, found: &mut BTreeSet<String>) {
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

/// The documents come by kind and name, whatever files they were in.
fn hash(documents: &[Document]) -> u64 {
    let mut bytes = vec![];
    for document in documents {
        write_text(document.kind.name(), &mut bytes);
        write(&document.value, &mut bytes);
    }
    xxh3_64(&bytes)
}

/// Writes a value in the one form that all equal values share. Two different ones never look the same.
fn write(value: &Value, to: &mut Vec<u8>) {
    match value {
        Value::Null => to.push(0),
        Value::Bool(value) => to.extend([1, u8::from(*value)]),
        Value::Number(value) => {
            to.push(2);
            // Adding zero turns -0 into 0, which is equal to it.
            to.extend((value + 0.0).to_bits().to_le_bytes());
        }
        Value::Text(value) => {
            to.push(3);
            write_text(value, to);
        }
        Value::List(items) => {
            to.push(4);
            to.extend((items.len() as u64).to_le_bytes());
            items.iter().for_each(|item| write(item, to));
        }
        Value::Map(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by_key(|(key, _)| *key);
            to.push(5);
            to.extend((entries.len() as u64).to_le_bytes());
            for (key, value) in entries {
                write_text(key, to);
                write(value, to);
            }
        }
    }
}

fn write_text(text: &str, to: &mut Vec<u8>) {
    to.extend((text.len() as u64).to_le_bytes());
    to.extend(text.as_bytes());
}

fn most_mana(controllers: &[ControllerDef], config: ControllerId) -> Option<f64> {
    let mut controllers = controllers.iter();
    let controller = controllers.find(|c| ControllerId::of(&c.name) == config)?;
    let mut attributes = controller.attribute_sets.iter().flat_map(|s| &s.attributes);
    match attributes.find(|a| a.name == "Mana")?.max? {
        Bound::Value(most) => Some(most),
        Bound::Attribute(_) => None,
    }
}

fn at(position: Vec3) -> Transform {
    Transform {
        position,
        ..Transform::default()
    }
}

fn region(region: &kepler_content::Region) -> Region {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "physics has f32, and checks the range"
    )]
    let small = |number: f64| number as f32;
    let vector = |[x, y, z]: [f64; 3]| Vec3::new(small(x), small(y), small(z));
    Region {
        shape: match region.shape {
            kepler_content::Shape::Sphere { radius } => kepler_physics::Shape::Sphere {
                radius: small(radius),
            },
            kepler_content::Shape::Box { half_extents } => kepler_physics::Shape::Box {
                half: vector(half_extents),
            },
        },
        at: at(vector(region.origin)),
    }
}
