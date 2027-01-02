//! Reads a scenario. What the runtime can't do yet is an error, never ignored.

use kepler_math::Pcg32;
use kepler_ugas::content::{
    AbilityDef, AbilityGrant, Affiliation, AttributeDef, AttributeSet, Bound, Calculation, Change,
    Content, ControllerDef, CurveDef, Definitions, Duration, EffectDef, ExecutionPolicy, Magnitude,
    Modifier, Operation, OverflowPolicy, Period, Tag, Task,
};
use kepler_ugas::{AbilityId, AttributeId, CurveId, EffectId, InputId, TagId};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::sync::Arc;

/// The controller of a scenario that has only one.
pub const CONTROLLER: &str = "controller";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    #[serde(rename = "id")]
    _id: String,
    series: String,
    #[serde(rename = "title")]
    _title: String,
    #[serde(rename = "spec")]
    _spec: Vec<String>,
    #[serde(rename = "comment")]
    _comment: Option<String>,
    pub world: World,
    pub timeline: Vec<Entry>,
    pub duration: f64,
    pub expect: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct World {
    /// Of the one controller. Else there are `controllers`, or `configurations` and a `scene`.
    attributes: Option<Vec<Attribute>>,
    #[serde(default)]
    controllers: Vec<ControllerObject>,
    #[serde(default)]
    configurations: Vec<Configuration>,
    scene: Option<Scene>,
    abilities: Option<Vec<Ability>>,
    effects: Vec<Effect>,
    #[serde(default)]
    curves: Vec<Curve>,
    #[serde(default)]
    grants: Vec<Grant>,
    #[serde(default)]
    owned_tags: Vec<String>,
    seed: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControllerObject {
    id: String,
    attributes: Vec<Attribute>,
    #[serde(default)]
    owned_tags: Vec<String>,
    seed: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Configuration {
    name: String,
    attributes: Vec<Attribute>,
    #[serde(default)]
    owned_tags: Vec<String>,
    #[serde(default)]
    startup_effects: Vec<String>,
    team: Option<String>,
    seed: Option<String>,
}

/// Regions and the other fields of a placement come with a scene loader.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scene {
    #[serde(rename = "name")]
    _name: String,
    placements: Vec<Placement>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Placement {
    controller: String,
    instance_id: String,
    position: Option<[f64; 3]>,
    team: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Ability {
    name: String,
    #[serde(default)]
    ability_tags: Vec<String>,
    #[serde(default)]
    block_abilities_with_tags: Vec<String>,
    #[serde(default)]
    cancel_abilities_with_tags: Vec<String>,
    #[serde(default)]
    activation_required_tags: Vec<String>,
    #[serde(default)]
    activation_blocked_tags: Vec<String>,
    #[serde(default)]
    activation_owned_tags: Vec<String>,
    cost: Option<String>,
    cooldown: Option<String>,
    max_range: Option<f64>,
    target: Option<String>,
    #[serde(default)]
    tasks: Vec<TaskObject>,
    /// The short form of tasks.
    #[serde(default)]
    effects: Vec<ShortTask>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskObject {
    r#type: String,
    #[serde(default)]
    params: Params,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Params {
    effect_class: Option<String>,
    duration: Option<f64>,
    affiliation: Option<String>,
    max_range: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShortTask {
    effect: String,
    target: String,
}

/// A controller at the start of a scenario.
pub struct Start {
    /// How the scenario calls it.
    pub id: String,
    pub config: String,
    pub seed: u64,
    pub position: Option<[f64; 3]>,
    /// In place of the one of the configuration.
    pub team: Option<String>,
    pub effects: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Curve {
    name: String,
    points: Vec<Point>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Point {
    r#in: f64,
    out: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Grant {
    ability_class: String,
    level: Option<NonZeroU32>,
    input_id: Option<String>,
}

/// One grant of an ability, as `activate` and `ungrant` name it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrantName {
    /// The grant that the effect of this entry holds, or its `entry`-th one of the ability.
    pub held_by: Option<String>,
    #[serde(default)]
    pub entry: usize,
    /// The one that this `grant` entry made.
    pub grant: Option<String>,
    /// Among all grants of the ability.
    pub position: Option<usize>,
}

/// One call to the runtime.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub at: f64,
    apply: Option<String>,
    grant: Option<String>,
    activate: Option<String>,
    trigger: Option<String>,
    ungrant: Option<String>,
    destroy: Option<String>,
    /// Who activates or triggers.
    controller: Option<String>,
    /// Whom the effect is applied to, or whom the activation names.
    target: Option<String>,
    handle: Option<GrantName>,
    save: Option<String>,
    restore: Option<String>,
    load: Option<Value>,
    advance: Option<Value>,
    by: Option<f64>,
    r#as: Option<String>,
    timestamp: Option<f64>,
    pub id: Option<String>,
    level: Option<NonZeroU32>,
    input: Option<String>,
    remove_at: Option<f64>,
    ungrant_at: Option<f64>,
    /// Only a load of a whole world takes one, and those are pending.
    #[serde(rename = "expected_time")]
    _expected_time: Option<f64>,
    #[serde(rename = "comment")]
    _comment: Option<String>,
}

/// What an entry asks for.
pub enum Call<'a> {
    Apply(&'a str, NonZeroU32, &'a str),
    Grant(AbilityGrant),
    Activate {
        controller: &'a str,
        ability: &'a str,
        grant: Option<&'a GrantName>,
        target: Option<&'a str>,
    },
    Trigger(&'a str, InputId),
    Ungrant(&'a str, &'a GrantName),
    Destroy(&'a str),
    Document(DocumentCall<'a>),
}

pub enum DocumentCall<'a> {
    Save(&'a str),
    Restore(&'a str),
    /// A document that is written in the scenario.
    Load(&'a Value),
    Advance {
        /// The name of a document, or a document.
        from: &'a Value,
        by: f64,
        to: &'a str,
        timestamp: Option<f64>,
    },
}

impl Entry {
    /// What it does with a document. `None` if it has nothing to do with one.
    fn document_call(&self) -> Option<Result<DocumentCall<'_>, String>> {
        let timestamp = self.timestamp;
        let call = match (&self.save, &self.restore, &self.load, &self.advance) {
            (None, None, None, None) => return None,
            (Some(name), None, None, None) => DocumentCall::Save(name),
            (None, Some(name), None, None) => DocumentCall::Restore(name),
            (None, None, Some(document), None) => DocumentCall::Load(document),
            (None, None, None, Some(from)) => match (self.by, &self.r#as) {
                (Some(by), Some(to)) => {
                    return Some(Ok(DocumentCall::Advance {
                        from,
                        by,
                        to,
                        timestamp,
                    }));
                }
                _ => return Some(Err("an advance without `by` or `as`".into())),
            },
            _ => return Some(Err("an entry does two things with documents".into())),
        };
        Some(Ok(call))
    }

    pub fn has_document(&self) -> bool {
        self.document_call().is_some()
    }

    pub fn call(&self) -> Result<Call<'_>, String> {
        let level = self.level.unwrap_or(NonZeroU32::MIN);
        if let Some(call) = self.document_call() {
            return Ok(Call::Document(call?));
        }
        let misfit = Err("an entry has fields that don't fit together".to_owned());
        let has_end = self.remove_at.is_some() || self.ungrant_at.is_some();
        let kinds = [
            &self.apply,
            &self.grant,
            &self.activate,
            &self.trigger,
            &self.ungrant,
            &self.destroy,
        ];
        let kinds: Vec<_> = kinds.iter().map(|kind| kind.as_deref()).collect();
        let is_plain = !has_end && self.level.is_none() && self.input.is_none();
        let controller = self.controller.as_deref().unwrap_or(CONTROLLER);
        let (target, handle) = (self.target.as_deref(), self.handle.as_ref());
        match kinds[..] {
            [Some(effect), None, None, None, None, None]
                if self.input.is_none()
                    && self.ungrant_at.is_none()
                    && self.controller.is_none()
                    && handle.is_none() =>
            {
                Ok(Call::Apply(effect, level, target.unwrap_or(CONTROLLER)))
            }
            [None, Some(ability), None, None, None, None]
                if self.remove_at.is_none()
                    && self.controller.is_none()
                    && target.is_none()
                    && handle.is_none() =>
            {
                Ok(Call::Grant(AbilityGrant {
                    ability: AbilityId::of(ability),
                    level,
                    input: self.input.as_deref().map(InputId::of),
                }))
            }
            [None, None, Some(ability), None, None, None] if is_plain => Ok(Call::Activate {
                controller,
                ability,
                grant: handle,
                target,
            }),
            [None, None, None, Some(input), None, None]
                if is_plain && target.is_none() && handle.is_none() =>
            {
                Ok(Call::Trigger(controller, InputId::of(input)))
            }
            [None, None, None, None, Some(ability), None]
                if is_plain && self.controller.is_none() && target.is_none() =>
            {
                let grant = handle.ok_or("an `ungrant` without a `handle`")?;
                Ok(Call::Ungrant(ability, grant))
            }
            [None, None, None, None, None, Some(gone)]
                if is_plain
                    && self.controller.is_none()
                    && target.is_none()
                    && handle.is_none() =>
            {
                Ok(Call::Destroy(gone))
            }
            _ => misfit,
        }
    }

    /// When the instance or the grant is removed.
    pub fn end(&self) -> Option<f64> {
        self.remove_at.or(self.ungrant_at)
    }
}

#[derive(Deserialize)]
#[serde(try_from = "Value", bound = "T: DeserializeOwned")]
enum NumberOr<T> {
    Number(f64),
    Other(T),
}

impl<T: DeserializeOwned> TryFrom<Value> for NumberOr<T> {
    type Error = serde_json::Error;

    fn try_from(json: Value) -> Result<Self, Self::Error> {
        match json.as_f64() {
            Some(number) => Ok(Self::Number(number)),
            None => serde_json::from_value(json).map(Self::Other),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Attribute {
    name: String,
    base_value: f64,
    min: Option<NumberOr<String>>,
    max: Option<NumberOr<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Effect {
    name: String,
    duration_policy: Option<String>,
    duration: Option<NumberOr<Scalable>>,
    period: Option<NumberOr<PeriodObject>>,
    #[serde(default)]
    modifiers: Vec<ModifierObject>,
    #[serde(default)]
    granted_tags: Vec<String>,
    #[serde(default)]
    application_required_tags: Vec<String>,
    #[serde(default)]
    application_blocked_tags: Vec<String>,
    execution_policy: Option<String>,
    max_instances: Option<u32>,
    overflow_policy: Option<String>,
    #[serde(default)]
    priority: i64,
    #[serde(default)]
    gameplay_cues: Vec<String>,
    #[serde(default)]
    effect_tags: Vec<String>,
    #[serde(default)]
    remove_effects_with_tags: Vec<String>,
    #[serde(default)]
    expiration_effects: Vec<String>,
    #[serde(default)]
    granted_abilities: Vec<Grant>,
    #[serde(default)]
    executions: Vec<Execution>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Execution {
    roll: Roll,
}

/// The one calculation of the corpus.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Roll {
    attribute: String,
    min: i64,
    max: i64,
    scale: f64,
}

impl Calculation for Roll {
    fn execute(&self, random: &mut Pcg32) -> Vec<Change> {
        let roll = random.next_int(self.min, self.max).expect("a valid range");
        vec![Change {
            attribute: AttributeId::of(&self.attribute),
            operation: Operation::Add,
            magnitude: self.scale * f64::from(roll),
        }]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PeriodObject {
    period: f64,
    #[serde(default)]
    execute_on_application: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModifierObject {
    attribute: String,
    operation: String,
    magnitude: NumberOr<Scalable>,
    channel: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scalable {
    r#type: String,
    curve: String,
    value: Option<f64>,
}

fn magnitude(json: NumberOr<Scalable>) -> Result<Magnitude, String> {
    match json {
        NumberOr::Number(value) => Ok(Magnitude::Value(value)),
        NumberOr::Other(m) if m.r#type == "ScalableFloat" => Ok(Magnitude::Curve {
            curve: CurveId::of(&m.curve),
            factor: m.value.unwrap_or(1.0),
        }),
        NumberOr::Other(m) => Err(format!("not supported: a magnitude of type {}", m.r#type)),
    }
}

fn grants(json: Vec<Grant>) -> Vec<AbilityGrant> {
    json.into_iter()
        .map(|g| AbilityGrant {
            ability: AbilityId::of(&g.ability_class),
            level: g.level.unwrap_or(NonZeroU32::MIN),
            input: g.input_id.as_deref().map(InputId::of),
        })
        .collect()
}

fn affiliation(name: &str) -> Result<Affiliation, String> {
    Ok(match name {
        "Any" => Affiliation::Any,
        "Allied" => Affiliation::Allied,
        "Hostile" => Affiliation::Hostile,
        "Neutral" => Affiliation::Neutral,
        "SelfOnly" => Affiliation::SelfOnly,
        "ExcludeSelf" => Affiliation::ExcludeSelf,
        other => return Err(format!("not supported: the affiliation {other}")),
    })
}

fn task(json: TaskObject) -> Result<Task, String> {
    let params = json.params;
    let effect = params.effect_class.as_deref().map(EffectId::of);
    let is_target = json.r#type == "ApplyEffectToTarget";
    if !is_target && (params.affiliation.is_some() || params.max_range.is_some()) {
        return Err(format!("not supported: a parameter of {}", json.r#type));
    }
    Ok(match (json.r#type.as_str(), effect, params.duration) {
        ("WaitDelay", None, Some(seconds)) => Task::WaitDelay(seconds),
        ("ApplyEffectToOwner", Some(effect), None) => Task::ApplyEffectToOwner(effect),
        ("RemoveEffectFromOwner", Some(effect), None) => Task::RemoveEffectFromOwner(effect),
        ("ApplyEffectToTarget", Some(effect), None) => Task::ApplyEffectToTarget {
            effect,
            max_range: params.max_range,
            affiliation: params.affiliation.as_deref().map(affiliation).transpose()?,
            require: vec![],
            exclude: vec![],
        },
        (other, ..) => return Err(format!("not supported: the task {other}")),
    })
}

fn ability(json: Ability) -> Result<AbilityDef, String> {
    let tags = |names: &[String]| names.iter().map(|n| Tag::new(n)).collect::<Vec<_>>();
    let ids = |names: &[String]| names.iter().map(|n| TagId::of(n)).collect::<Vec<_>>();
    let short = json.effects.into_iter().map(|short| TaskObject {
        r#type: format!("ApplyEffectTo{}", short.target),
        params: Params {
            effect_class: Some(short.effect),
            ..Params::default()
        },
    });
    Ok(AbilityDef {
        name: json.name,
        ability_tags: tags(&json.ability_tags),
        block_abilities_with: ids(&json.block_abilities_with_tags),
        cancel_abilities_with: ids(&json.cancel_abilities_with_tags),
        required_tags: ids(&json.activation_required_tags),
        blocked_tags: ids(&json.activation_blocked_tags),
        owned_tags: tags(&json.activation_owned_tags),
        cost: json.cost.as_deref().map(EffectId::of),
        cooldown: json.cooldown.as_deref().map(EffectId::of),
        max_range: json.max_range,
        target: json.target.as_deref().map(affiliation).transpose()?,
        tasks: json
            .tasks
            .into_iter()
            .chain(short)
            .map(task)
            .collect::<Result<_, _>>()?,
        // The core corpus writes no `asyncValidation`: the behavior corpus has it.
        async_validation: None,
    })
}

fn controller(name: &str, attributes: Vec<Attribute>, owned_tags: &[String]) -> ControllerDef {
    let bound = |json: Option<NumberOr<String>>| {
        json.map(|b| match b {
            NumberOr::Number(value) => Bound::Value(value),
            NumberOr::Other(name) => Bound::Attribute(AttributeId::of(&name)),
        })
    };
    let attributes = attributes.into_iter().map(|a| AttributeDef {
        name: a.name,
        base: a.base_value,
        min: bound(a.min),
        max: bound(a.max),
    });
    ControllerDef {
        name: name.into(),
        attribute_sets: vec![AttributeSet {
            name: "attributes".into(),
            attributes: attributes.collect(),
        }],
        owned_tags: owned_tags.iter().map(|n| Tag::new(n)).collect(),
        ..ControllerDef::default()
    }
}

/// The abilities and inputs that a list of grants names.
fn names(grants: &[Grant]) -> impl Iterator<Item = (String, Option<String>)> {
    grants
        .iter()
        .map(|g| (g.ability_class.clone(), g.input_id.clone()))
}

fn effect(json: Effect) -> Result<EffectDef, String> {
    let unknown = |what: &str| Err(format!("not supported: {what}"));
    let duration = match (json.duration_policy.as_deref(), json.duration) {
        (Some("Instant") | None, None) => Duration::Instant,
        (Some("Infinite"), None) => Duration::Infinite,
        (Some("HasDuration") | None, Some(length)) => Duration::HasDuration(magnitude(length)?),
        (policy, _) => return unknown(policy.unwrap_or_default()),
    };
    let modifier = |m: ModifierObject| {
        Ok::<_, String>(Modifier {
            attribute: AttributeId::of(&m.attribute),
            operation: match m.operation.as_str() {
                "Add" => Operation::Add,
                "Multiply" => Operation::Multiply,
                "AddPost" => Operation::AddPost,
                "Override" => Operation::Override,
                other => return Err(format!("not supported: {other}")),
            },
            magnitude: magnitude(m.magnitude)?,
            channel: m.channel,
        })
    };
    let tags = |names: Vec<String>| names.iter().map(|n| Tag::new(n)).collect::<Vec<_>>();
    let ids = |names: Vec<String>| names.iter().map(|n| TagId::of(n)).collect::<Vec<_>>();
    Ok(EffectDef {
        name: json.name,
        duration,
        period: json.period.map(|p| match p {
            NumberOr::Number(seconds) => Period {
                seconds,
                execute_on_application: false,
            },
            NumberOr::Other(p) => Period {
                seconds: p.period,
                execute_on_application: p.execute_on_application,
            },
        }),
        modifiers: json
            .modifiers
            .into_iter()
            .map(modifier)
            .collect::<Result<_, _>>()?,
        granted_tags: tags(json.granted_tags),
        required_tags: ids(json.application_required_tags),
        blocked_tags: ids(json.application_blocked_tags),
        execution_policy: match json.execution_policy.as_deref() {
            None | Some("RunInParallel") => ExecutionPolicy::RunInParallel,
            Some("RunInSequence") => ExecutionPolicy::RunInSequence,
            Some("RunInMerge") => ExecutionPolicy::RunInMerge,
            Some(other) => return unknown(other),
        },
        max_instances: json.max_instances,
        overflow_policy: match json.overflow_policy.as_deref() {
            None | Some("Reject") => OverflowPolicy::Reject,
            Some("RefreshDuration") => OverflowPolicy::RefreshDuration,
            Some("ReplaceOldest") => OverflowPolicy::ReplaceOldest,
            Some(other) => return unknown(other),
        },
        priority: json.priority,
        cues: tags(json.gameplay_cues),
        calculations: json
            .executions
            .into_iter()
            .map(|e| Arc::new(e.roll) as Arc<dyn Calculation>)
            .collect(),
        granted_abilities: grants(json.granted_abilities),
        effect_tags: tags(json.effect_tags),
        remove_effects_with: ids(json.remove_effects_with_tags),
        expiration_effects: json
            .expiration_effects
            .iter()
            .map(|n| EffectId::of(n))
            .collect(),
    })
}

impl Scenario {
    pub fn read(json: &str) -> Result<Self, String> {
        let scenario: Self = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut ids = BTreeSet::new();
        if !scenario
            .timeline
            .iter()
            .filter_map(|e| e.id.as_ref())
            .all(|id| ids.insert(id))
        {
            return Err("two entries have the same id".into());
        }
        Ok(scenario)
    }

    /// Whether the core corpus may have it. Only then its entity has a document at every instant.
    pub fn is_core(&self) -> bool {
        self.series != "E"
    }
}

impl World {
    /// Required if something draws from it, so that no scenario depends on a seed of our choice.
    fn seed(&self, seed: Option<&String>) -> Result<u64, String> {
        match seed {
            Some(seed) => seed.parse().map_err(|e| format!("the seed {seed}: {e}")),
            None if self.effects.iter().any(|e| !e.executions.is_empty()) => {
                Err("an effect draws, but the world has no seed".into())
            }
            None => Ok(0),
        }
    }

    /// In the order they are made.
    pub fn starts(&self) -> Result<Vec<Start>, String> {
        let start = |id: &str, seed| {
            Ok::<_, String>(Start {
                id: id.into(),
                config: id.into(),
                seed: self.seed(seed)?,
                position: None,
                team: None,
                effects: vec![],
            })
        };
        let several = self.controllers.iter();
        match (&self.attributes, &self.scene) {
            (Some(_), None) if self.controllers.is_empty() && self.configurations.is_empty() => {
                Ok(vec![start(CONTROLLER, self.seed.as_ref())?])
            }
            (None, None) if self.configurations.is_empty() && self.seed.is_none() => {
                several.map(|c| start(&c.id, c.seed.as_ref())).collect()
            }
            (None, Some(scene)) if self.controllers.is_empty() && self.seed.is_none() => {
                let placements = scene.placements.iter();
                let starts = placements.map(|placement| {
                    let mut configs = self.configurations.iter();
                    let config = configs.find(|c| c.name == placement.controller);
                    let config = config.ok_or("a placement without a configuration")?;
                    Ok(Start {
                        config: config.name.clone(),
                        position: placement.position,
                        team: placement.team.clone(),
                        effects: config.startup_effects.clone(),
                        ..start(&placement.instance_id, config.seed.as_ref())?
                    })
                });
                starts.collect()
            }
            _ => Err("a world has fields that don't fit together".into()),
        }
    }

    /// A core world only grants abilities, so they have a name and nothing else.
    pub fn content(self, timeline: &[Entry]) -> Result<Content, String> {
        let held = self
            .effects
            .iter()
            .flat_map(|e| names(&e.granted_abilities));
        let called = timeline
            .iter()
            .filter_map(|e| Some((e.grant.clone()?, e.input.clone())));
        let (granted, inputs): (Vec<_>, Vec<_>) =
            names(&self.grants).chain(held).chain(called).unzip();
        let abilities = match self.abilities {
            Some(abilities) => abilities
                .into_iter()
                .map(ability)
                .collect::<Result<_, _>>()?,
            None => granted
                .into_iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|name| AbilityDef {
                    name,
                    ..AbilityDef::default()
                })
                .collect(),
        };
        let mut controllers = vec![];
        if let Some(attributes) = self.attributes {
            controllers.push(ControllerDef {
                abilities: grants(self.grants),
                ..controller(CONTROLLER, attributes, &self.owned_tags)
            });
        } else if !self.grants.is_empty() || !self.owned_tags.is_empty() {
            return Err("a world has fields that don't fit together".into());
        }
        for c in self.controllers {
            controllers.push(controller(&c.id, c.attributes, &c.owned_tags));
        }
        for c in self.configurations {
            controllers.push(ControllerDef {
                team: c.team,
                ..controller(&c.name, c.attributes, &c.owned_tags)
            });
        }
        let effects = self
            .effects
            .into_iter()
            .map(effect)
            .collect::<Result<_, _>>()?;
        let curves = self
            .curves
            .into_iter()
            .map(|c| CurveDef {
                name: c.name,
                points: c.points.iter().map(|p| (p.r#in, p.out)).collect(),
            })
            .collect();
        Content::new(Definitions {
            effects,
            controllers,
            curves,
            abilities,
            inputs: inputs.into_iter().flatten().collect(),
        })
        .map_err(|e| e.to_string())
    }
}
