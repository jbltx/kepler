//! A UGAS scene as a [`Game`]: controllers on named entities, with effects to apply to them and
//! abilities that they cast.

use crate::diff::{Name, Place, Reading, Value};
use crate::run::Game;
use crate::why::Explain;
use kepler_ecs::codec::{CodecError, Writer};
use kepler_ecs::{Entity, Schedule, World};
use kepler_ugas::content::{self, Content, Definitions, InvalidContent};
use kepler_ugas::{
    AbilityId, AttributeId, ControllerId, EffectId, EffectSpec, NotActivated, Rejected,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::num::NonZeroU32;
use std::sync::Arc;
use xxhash_rust::xxh3::xxh3_64;

/// What a scene starts from. It reads from JSON, such as
/// `{"effects": [...], "controllers": [...], "entities": [{"name": "walker", "controller": "GC_Walker"}]}`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    #[serde(default)]
    pub effects: Vec<Effect>,
    #[serde(default)]
    pub abilities: Vec<Ability>,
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ability {
    pub name: String,
    /// An instant effect that the owner pays with.
    #[serde(default)]
    pub cost: Option<String>,
    /// An effect that grants a tag below `Cooldown`. The owner can't cast again while it has the tag.
    #[serde(default)]
    pub cooldown: Option<String>,
    #[serde(default)]
    pub tasks: Vec<Task>,
}

/// One step of an ability.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Task {
    /// In seconds.
    Wait(f64),
    /// Applies this effect to the target of the cast.
    ApplyToTarget(String),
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
    /// `multiply` modifiers in one channel add up before they multiply.
    #[serde(default)]
    pub channel: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Add,
    Multiply,
    AddPost,
    Override,
}

impl From<Operation> for content::Operation {
    fn from(operation: Operation) -> Self {
        match operation {
            Operation::Add => Self::Add,
            Operation::Multiply => Self::Multiply,
            Operation::AddPost => Self::AddPost,
            Operation::Override => Self::Override,
        }
    }
}

impl From<content::Operation> for Operation {
    fn from(operation: content::Operation) -> Self {
        match operation {
            content::Operation::Add => Self::Add,
            content::Operation::Multiply => Self::Multiply,
            content::Operation::AddPost => Self::AddPost,
            content::Operation::Override => Self::Override,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Controller {
    pub name: String,
    pub attributes: Vec<Attribute>,
    /// The abilities that it has from the start.
    #[serde(default)]
    pub abilities: Vec<String>,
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

    /// Whether a run of `before` can go on with this scene. Entities, Base Values and who has which
    /// ability are in the state, so a change to them would do nothing.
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
            let abilities = |scene: &Self| {
                let found = scene.controllers.iter().find(|c| c.name == *controller);
                found.map(|c| c.abilities.clone())
            };
            if abilities(self) != abilities(before) {
                return Err(Wrong::InState(format!("the abilities of `{controller}`")));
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
                    operation: m.operation.into(),
                    magnitude: content::Magnitude::Value(m.value),
                    channel: m.channel.clone(),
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
            abilities: c
                .abilities
                .iter()
                .map(|name| content::AbilityGrant::new(AbilityId::of(name)))
                .collect(),
            ..content::ControllerDef::default()
        });
        let abilities = self.abilities.iter().map(|ability| content::AbilityDef {
            name: ability.name.clone(),
            cost: ability.cost.as_deref().map(EffectId::of),
            cooldown: ability.cooldown.as_deref().map(EffectId::of),
            tasks: ability
                .tasks
                .iter()
                .map(|task| match task {
                    Task::Wait(seconds) => content::Task::WaitDelay(*seconds),
                    Task::ApplyToTarget(effect) => content::Task::ApplyEffectToTarget {
                        effect: EffectId::of(effect),
                        max_range: None,
                        // The cast names the target, also if that is the owner.
                        affiliation: Some(content::Affiliation::Any),
                        require: vec![],
                        exclude: vec![],
                    },
                })
                .collect(),
            ..content::AbilityDef::default()
        });
        Definitions {
            effects: effects.collect(),
            controllers: controllers.collect(),
            abilities: abilities.collect(),
            ..Definitions::default()
        }
    }
}

/// Something from outside that changes the scene. It reads from JSON, such as
/// `{"apply": {"effect": "GE_Burn", "to": "walker"}}`.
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
    /// An entity casts one of its abilities at an entity, which can be itself.
    Cast {
        ability: String,
        by: String,
        at: String,
    },
}

/// Why UGAS refused an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Effect(Rejected),
    Cast(NotActivated),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Effect(why) => why.fmt(f),
            Self::Cast(why) => why.fmt(f),
        }
    }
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
    NoAbility(String),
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
            Self::NoAbility(name) => write!(f, "no ability is named `{name}`"),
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
        // UGAS would go on without what can't work. In a scene, that hides a mistake.
        if let Some(warning) = content.warnings().first() {
            return Err(Wrong::Content(warning.clone()));
        }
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
    rejected: Option<Refusal>,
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

    /// Why UGAS refused the last input. `None` if it took it.
    #[must_use]
    pub fn rejected(&self) -> Option<Refusal> {
        self.rejected
    }

    /// A value such as `walker.Health`, the Current Value, or `walker.Health.base`.
    ///
    /// # Errors
    /// If there is no such entity or attribute, or if names with dots make it mean two values.
    pub fn observe(&self, path: &str) -> Result<f64, Wrong> {
        let found = find(&self.world, path, |name| self.entity(name))?;
        Ok(found.value)
    }
}

/// What [`Game::values`] should have for an entity with a controller: all attributes and the active
/// effects. Nothing for any other entity.
#[must_use]
pub fn readings(world: &World, entity: Entity) -> Vec<(Reading, Value)> {
    let Some(view) = kepler_ugas::view(world, entity) else {
        return vec![];
    };
    let mut readings = vec![];
    for attribute in view.attributes() {
        let id = AttributeId::of(attribute);
        for (base, value) in [(false, view.current(id)), (true, view.base(id))] {
            if let Some(value) = value {
                let name = attribute.to_owned();
                readings.push((Reading::Attribute { name, base }, value.into()));
            }
        }
    }
    let effects = effects(world, entity).join(", ");
    readings.push((Reading::Effects, Value::Text(effects)));
    readings
}

/// The active effects of an entity as text, such as `GE_Burn until 3 s` or `GE_Armor level 2`.
#[must_use]
pub fn effects(world: &World, entity: Entity) -> Vec<String> {
    let Some(view) = kepler_ugas::view(world, entity) else {
        return vec![];
    };
    let content = kepler_ugas::content_of(world);
    let effects = view.effects().map(|active| {
        let known = content.effect(active.effect);
        let mut text = known.map_or_else(String::new, |effect| Name(&effect.name).to_string());
        if active.level > NonZeroU32::MIN {
            text += &format!(" level {}", active.level);
        }
        if let Some(end) = active.end {
            text += &format!(" until {} s", end.seconds());
        }
        text
    });
    effects.collect()
}

/// A value that a path names.
pub(crate) struct Found {
    pub entity: Entity,
    pub name: String,
    pub attribute: String,
    /// The Base Value if the path asks for that, or else the Current Value.
    pub value: f64,
}

/// Finds a path such as `walker.Health` or `walker.Health.base`.
pub(crate) fn find(
    world: &World,
    path: &str,
    entity: impl Fn(&str) -> Option<Entity>,
) -> Result<Found, Wrong> {
    let (first, _) = path
        .split_once('.')
        .ok_or_else(|| Wrong::NoValue(path.into()))?;
    let mut wrong = Wrong::NoEntity(first.into());
    let mut found = None;
    // A name can have dots, so each dot can be the one after the entity.
    for (dot, _) in path.match_indices('.') {
        let (name, attribute) = (&path[..dot], &path[dot + 1..]);
        let Some(entity) = entity(name) else {
            continue;
        };
        wrong = Wrong::NoValue(path.into());
        let Some(view) = kepler_ugas::view(world, entity) else {
            continue;
        };
        let current = Some((attribute, view.current(AttributeId::of(attribute))));
        let of_base = attribute.strip_suffix(".base");
        let base = of_base.map(|attribute| (attribute, view.base(AttributeId::of(attribute))));
        for (attribute, value) in [current, base].into_iter().flatten() {
            let Some(value) = value else {
                continue;
            };
            let value = Found {
                entity,
                name: name.into(),
                attribute: attribute.into(),
                value,
            };
            if found.replace(value).is_some() {
                return Err(Wrong::Unclear(path.into()));
            }
        }
    }
    found.ok_or(wrong)
}

impl Explain for Ugas {
    fn entity(&self, name: &str) -> Option<Entity> {
        self.entity(name)
    }

    fn name(&self, entity: Entity) -> Option<String> {
        let mut entities = self.entities.iter();
        let found = entities.find(|(_, other)| **other == entity);
        found.map(|(name, _)| name.clone())
    }
}

impl Game for Ugas {
    const NAME: &'static str = "scene";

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
                self.rejected = kepler_ugas::apply(&mut self.world, target, spec)
                    .err()
                    .map(Refusal::Effect);
            }
            Input::Cast { ability, by, at } => {
                let entity = |name: &String| {
                    let found = self.entity(name);
                    found.ok_or_else(|| Wrong::NoEntity(name.clone()))
                };
                let (owner, target) = (entity(by)?, entity(at)?);
                let id = AbilityId::of(ability);
                if self.content.ability(id).is_none() {
                    return Err(Wrong::NoAbility(ability.clone()));
                }
                let cast = kepler_ugas::activate_by_name(&mut self.world, owner, id, Some(target));
                self.rejected = cast.err().map(Refusal::Cast);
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
        // Each tick of the world moves the clock to its end, so they must agree (UGAS §14.6).
        let expected = kepler_ugas::Time::from_ticks(self.world.tick());
        kepler_ugas::check(&self.world, Some(expected)).map_err(|unfit| unfit.to_string())
    }

    fn values(&self) -> BTreeMap<Place, Value> {
        let entities = self.entities.iter();
        let values = entities.flat_map(|(name, entity)| {
            readings(&self.world, *entity)
                .into_iter()
                .map(|(what, value)| {
                    let entity = name.clone();
                    (Place::Of { entity, what }, value)
                })
        });
        values.collect()
    }
}
