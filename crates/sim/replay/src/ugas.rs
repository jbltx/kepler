//! A UGAS scene as a [`Game`]: controllers on named entities, and effects to apply to them.

use crate::diff::{Name, Place, Reading, Value};
use crate::run::Game;
use kepler_ecs::codec::{CodecError, Writer};
use kepler_ecs::{Entity, Schedule, World};
use kepler_ugas::content::{self, Content, Definitions, InvalidContent};
use kepler_ugas::{AttributeId, ControllerId, EffectId, EffectSpec, Rejected, View};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::num::NonZeroU32;
use std::sync::Arc;
use xxhash_rust::xxh3::xxh3_64;

/// What a scene starts from. It reads from JSON, such as
/// `{"effects": [...], "controllers": [...], "entities": [{"name": "hero", "controller": "GC_Hero"}]}`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    #[serde(default)]
    pub effects: Vec<Effect>,
    #[serde(default)]
    pub controllers: Vec<Controller>,
    /// Each gets a controller, in this order.
    #[serde(default)]
    pub entities: Vec<Placement>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effect {
    pub name: String,
    #[serde(default)]
    pub duration: Duration,
    #[serde(default)]
    pub period: Option<Period>,
    #[serde(default)]
    pub modifiers: Vec<Modifier>,
    #[serde(default)]
    pub granted_tags: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Duration {
    #[default]
    Instant,
    Infinite,
    Seconds(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Period {
    pub seconds: f64,
    #[serde(default)]
    pub execute_on_application: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Modifier {
    pub attribute: String,
    pub operation: Operation,
    pub value: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Add,
    Multiply,
    AddPost,
    Override,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Controller {
    pub name: String,
    pub attributes: Vec<Attribute>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attribute {
    pub name: String,
    pub base: f64,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}

/// An entity of the scene. Inputs and observations use its name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub name: String,
    pub controller: String,
}

impl Scene {
    /// The content hash of a replay. Any change to the scene changes it.
    ///
    /// # Errors
    /// If a number is NaN or infinite. JSON has neither.
    pub fn hash(&self) -> Result<u64, CodecError> {
        let mut bytes = Writer::new();
        bytes.value(self)?;
        Ok(xxh3_64(bytes.as_bytes()))
    }

    /// Whether a run of `before` can go on with this scene. Entities and Base Values are in the state,
    /// so a change to them would do nothing.
    ///
    /// # Errors
    /// Names what such a run can't change.
    pub fn can_follow(&self, before: &Self) -> Result<(), Wrong> {
        if self.entities != before.entities {
            return Err(Wrong::InState("the entities".into()));
        }
        let start = |scene: &Self, name: &str| {
            let found = scene.controllers.iter().find(|c| c.name == name);
            let attributes = found.map(|c| c.attributes.iter().map(|a| (a.name.clone(), a.base)));
            attributes.map(Iterator::collect::<Vec<_>>)
        };
        for Placement { controller, .. } in &self.entities {
            if start(self, controller) != start(before, controller) {
                return Err(Wrong::InState(format!(
                    "the attributes of `{controller}` or their base values"
                )));
            }
        }
        Ok(())
    }

    fn definitions(&self) -> Definitions {
        let effects = self.effects.iter().map(|effect| content::EffectDef {
            name: effect.name.clone(),
            duration: match effect.duration {
                Duration::Instant => content::Duration::Instant,
                Duration::Infinite => content::Duration::Infinite,
                Duration::Seconds(s) => {
                    content::Duration::HasDuration(content::Magnitude::Value(s))
                }
            },
            period: effect.period.map(|p| content::Period {
                seconds: p.seconds,
                execute_on_application: p.execute_on_application,
            }),
            modifiers: effect
                .modifiers
                .iter()
                .map(|m| content::Modifier {
                    attribute: AttributeId::of(&m.attribute),
                    operation: match m.operation {
                        Operation::Add => content::Operation::Add,
                        Operation::Multiply => content::Operation::Multiply,
                        Operation::AddPost => content::Operation::AddPost,
                        Operation::Override => content::Operation::Override,
                    },
                    magnitude: content::Magnitude::Value(m.value),
                    channel: None,
                })
                .collect(),
            granted_tags: effect
                .granted_tags
                .iter()
                .map(|t| content::Tag::new(t))
                .collect(),
            ..content::EffectDef::default()
        });
        let controllers = self.controllers.iter().map(|c| content::ControllerDef {
            name: c.name.clone(),
            attribute_sets: vec![content::AttributeSet {
                name: "Attributes".into(),
                attributes: c
                    .attributes
                    .iter()
                    .map(|a| content::AttributeDef {
                        name: a.name.clone(),
                        base: a.base,
                        min: a.min.map(content::Bound::Value),
                        max: a.max.map(content::Bound::Value),
                    })
                    .collect(),
            }],
            ..content::ControllerDef::default()
        });
        Definitions {
            effects: effects.collect(),
            controllers: controllers.collect(),
            ..Definitions::default()
        }
    }
}

/// Something from outside that changes the scene. It reads from JSON, such as
/// `{"apply": {"effect": "GE_Burn", "to": "hero"}}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    /// Applies an effect to an entity, at level 1 unless it says another.
    Apply {
        effect: String,
        to: String,
        #[serde(default)]
        level: Option<NonZeroU32>,
    },
}

/// A scene that can't start, an input it can't take, or a value it doesn't have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wrong {
    Content(InvalidContent),
    /// Two entities have this name.
    Twice(String),
    NoController(String),
    NoEntity(String),
    NoEffect(String),
    /// What [`Ugas::observe`] can't read.
    NoValue(String),
    /// [`Ugas::observe`] could read more than one value here.
    Unclear(String),
    /// A run that goes on can't change this.
    InState(String),
}

impl fmt::Display for Wrong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Content(e) => write!(f, "the content is wrong: {e}"),
            Self::Twice(name) => write!(f, "two entities are named `{name}`"),
            Self::NoController(name) => write!(f, "no controller is named `{name}`"),
            Self::NoEntity(name) => write!(f, "no entity is named `{name}`"),
            Self::NoEffect(name) => write!(f, "no effect is named `{name}`"),
            Self::NoValue(path) => write!(
                f,
                "`{path}` is no value: write <entity>.<attribute>, or <entity>.<attribute>.base"
            ),
            Self::Unclear(path) => write!(
                f,
                "`{path}` can mean two values, because of a dot in a name of the scene: rename the \
                 entity or the attribute"
            ),
            Self::InState(what) => write!(
                f,
                "a run that goes on can't change {what}: the state has them since tick 0. Play the \
                 changed script from the start instead"
            ),
        }
    }
}

impl std::error::Error for Wrong {}

/// A scene that is ready to start. To start it many times checks its content only once.
#[derive(Clone, Debug)]
pub struct Stage {
    content: Arc<Content>,
    entities: Vec<Placement>,
}

impl Stage {
    /// # Errors
    /// If the content is wrong.
    pub fn new(scene: &Scene) -> Result<Self, Wrong> {
        let content = Content::new(scene.definitions()).map_err(Wrong::Content)?;
        Ok(Self {
            content: Arc::new(content),
            entities: scene.entities.clone(),
        })
    }

    /// The scene at tick 0. Each entity's random stream follows from `seed` and its name.
    ///
    /// # Errors
    /// If two entities have one name, or a controller is missing.
    pub fn start(&self, seed: u64) -> Result<Ugas, Wrong> {
        let content = Arc::clone(&self.content);
        let mut world = World::new();
        kepler_ugas::install(&mut world, Arc::clone(&content));
        let mut entities = BTreeMap::new();
        for placement in &self.entities {
            let entity = world.spawn();
            if entities.insert(placement.name.clone(), entity).is_some() {
                return Err(Wrong::Twice(placement.name.clone()));
            }
            let config = ControllerId::of(&placement.controller);
            let stream = seed ^ xxh3_64(placement.name.as_bytes());
            kepler_ugas::add_controller(&mut world, entity, config, stream)
                .map_err(|_| Wrong::NoController(placement.controller.clone()))?;
        }
        let mut schedule = Schedule::new();
        schedule.add("ugas", kepler_ugas::tick);
        Ok(Ugas {
            world,
            schedule,
            content,
            entities,
            rejected: None,
        })
    }
}

/// A running scene.
pub struct Ugas {
    world: World,
    schedule: Schedule,
    content: Arc<Content>,
    entities: BTreeMap<String, Entity>,
    rejected: Option<Rejected>,
}

impl Ugas {
    /// The scene at tick 0, as [`Stage::start`] gives it.
    ///
    /// # Errors
    /// If the content is wrong, two entities have one name, or a controller is missing.
    pub fn new(scene: &Scene, seed: u64) -> Result<Self, Wrong> {
        Stage::new(scene)?.start(seed)
    }

    #[must_use]
    pub fn entity(&self, name: &str) -> Option<Entity> {
        self.entities.get(name).copied()
    }

    /// The active effects of an entity, such as `GE_Burn until 3 s, GE_Armor level 2`.
    fn effects(&self, view: &View<'_>) -> String {
        let effects = view.effects().map(|active| {
            let known = self.content.effect(active.effect);
            let mut text = known.map_or_else(String::new, |effect| Name(&effect.name).to_string());
            if active.level > NonZeroU32::MIN {
                text += &format!(" level {}", active.level);
            }
            if let Some(end) = active.end {
                text += &format!(" until {} s", end.seconds());
            }
            text
        });
        effects.collect::<Vec<_>>().join(", ")
    }

    /// Why UGAS refused the last input. `None` if it took it.
    #[must_use]
    pub fn rejected(&self) -> Option<Rejected> {
        self.rejected
    }

    /// A value such as `hero.Health`, the Current Value, or `hero.Health.base`.
    ///
    /// # Errors
    /// If there is no such entity or attribute, or if names with dots make it mean two values.
    pub fn observe(&self, path: &str) -> Result<f64, Wrong> {
        let (first, _) = path
            .split_once('.')
            .ok_or_else(|| Wrong::NoValue(path.into()))?;
        let mut wrong = Wrong::NoEntity(first.into());
        let mut found = None;
        // A name can have dots, so each dot can be the one after the entity.
        for (dot, _) in path.match_indices('.') {
            let (name, attribute) = (&path[..dot], &path[dot + 1..]);
            let Some(entity) = self.entity(name) else {
                continue;
            };
            wrong = Wrong::NoValue(path.into());
            let Some(view) = kepler_ugas::view(&self.world, entity) else {
                continue;
            };
            let current = view.current(AttributeId::of(attribute));
            let of_base = attribute.strip_suffix(".base");
            let base = of_base.and_then(|attribute| view.base(AttributeId::of(attribute)));
            for value in [current, base].into_iter().flatten() {
                if found.replace(value).is_some() {
                    return Err(Wrong::Unclear(path.into()));
                }
            }
        }
        found.ok_or(wrong)
    }
}

impl Game for Ugas {
    type Input = Input;
    type Error = Wrong;

    fn input(&mut self, input: &Input) -> Result<(), Wrong> {
        match input {
            Input::Apply { effect, to, level } => {
                let target = self.entity(to).ok_or_else(|| Wrong::NoEntity(to.clone()))?;
                let id = EffectId::of(effect);
                if self.content.effect(id).is_none() {
                    return Err(Wrong::NoEffect(effect.clone()));
                }
                let spec = EffectSpec {
                    effect: id,
                    level: level.unwrap_or(NonZeroU32::MIN),
                };
                self.rejected = kepler_ugas::apply(&mut self.world, target, spec).err();
            }
        }
        Ok(())
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        self.schedule.tick(&mut self.world)
    }

    fn world(&self) -> &World {
        &self.world
    }

    fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    fn check(&self) -> Result<(), String> {
        kepler_ugas::check(&self.world).map_err(|missing| missing.to_string())
    }

    /// Of each entity, all attributes and the active effects.
    fn values(&self) -> BTreeMap<Place, Value> {
        let mut values = BTreeMap::new();
        for (name, entity) in &self.entities {
            let Some(view) = kepler_ugas::view(&self.world, *entity) else {
                continue;
            };
            let mut add = |what, value| {
                let entity = name.clone();
                values.insert(Place::Of { entity, what }, value);
            };
            for attribute in view.attributes() {
                let id = AttributeId::of(attribute);
                for (base, value) in [(false, view.current(id)), (true, view.base(id))] {
                    if let Some(value) = value {
                        let name = attribute.to_owned();
                        add(Reading::Attribute { name, base }, value.into());
                    }
                }
            }
            add(Reading::Effects, Value::Text(self.effects(&view)));
        }
        values
    }
}
