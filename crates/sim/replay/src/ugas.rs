//! A UGAS scene as a [`Game`]: controllers on named entities, and effects to apply to them.

use crate::run::Game;
use kepler_ecs::codec::{CodecError, Writer};
use kepler_ecs::{Entity, Schedule, World};
use kepler_ugas::content::{self, Content, Definitions, InvalidContent};
use kepler_ugas::{AttributeId, ControllerId, EffectId, EffectSpec, Rejected};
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
        }
    }
}

impl std::error::Error for Wrong {}

/// A running scene.
pub struct Ugas {
    world: World,
    schedule: Schedule,
    content: Arc<Content>,
    entities: BTreeMap<String, Entity>,
    rejected: Option<Rejected>,
}

impl Ugas {
    /// The scene at tick 0. Each entity's random stream follows from `seed` and its name.
    ///
    /// # Errors
    /// If the content is wrong, two entities have one name, or a controller is missing.
    pub fn new(scene: &Scene, seed: u64) -> Result<Self, Wrong> {
        let content = Arc::new(Content::new(scene.definitions()).map_err(Wrong::Content)?);
        let mut world = World::new();
        kepler_ugas::install(&mut world, Arc::clone(&content));
        let mut entities = BTreeMap::new();
        for placement in &scene.entities {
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
        Ok(Self {
            world,
            schedule,
            content,
            entities,
            rejected: None,
        })
    }

    #[must_use]
    pub fn entity(&self, name: &str) -> Option<Entity> {
        self.entities.get(name).copied()
    }

    /// Why UGAS refused the last input. `None` if it took it.
    #[must_use]
    pub fn rejected(&self) -> Option<Rejected> {
        self.rejected
    }

    /// A value such as `hero.Health`, the Current Value, or `hero.Health.base`.
    ///
    /// # Errors
    /// If there is no such entity or attribute.
    pub fn observe(&self, path: &str) -> Result<f64, Wrong> {
        let no_value = || Wrong::NoValue(path.into());
        let (name, attribute) = path.split_once('.').ok_or_else(no_value)?;
        let (attribute, base) = match attribute.strip_suffix(".base") {
            Some(attribute) => (attribute, true),
            None => (attribute, false),
        };
        let entity = self
            .entity(name)
            .ok_or_else(|| Wrong::NoEntity(name.into()))?;
        let view = kepler_ugas::view(&self.world, entity).ok_or_else(no_value)?;
        let id = AttributeId::of(attribute);
        if base {
            view.base(id)
        } else {
            view.current(id)
        }
        .ok_or_else(no_value)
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
}
