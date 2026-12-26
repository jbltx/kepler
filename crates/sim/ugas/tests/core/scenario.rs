//! Reads a scenario. What the runtime can't do yet is an error, never ignored.

use kepler_math::Pcg32;
use kepler_ugas::content::{
    AbilityGrant, AttributeDef, Bound, Calculation, Change, Content, ControllerDef, CurveDef,
    Definitions, Duration, EffectDef, ExecutionPolicy, Magnitude, Modifier, Operation,
    OverflowPolicy, Period, Tag,
};
use kepler_ugas::{AbilityId, AttributeId, CurveId, EffectId, InputId, TagId};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::sync::Arc;

/// The one controller of a scenario.
pub const CONTROLLER: &str = "controller";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    #[serde(rename = "id")]
    _id: String,
    #[serde(rename = "series")]
    _series: String,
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
    attributes: Vec<Attribute>,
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

/// Applies an effect or grants an ability.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub at: f64,
    apply: Option<String>,
    grant: Option<String>,
    pub id: Option<String>,
    level: Option<NonZeroU32>,
    input: Option<String>,
    remove_at: Option<f64>,
    ungrant_at: Option<f64>,
    #[serde(rename = "comment")]
    _comment: Option<String>,
}

/// What an entry asks for.
pub enum Call<'a> {
    Apply(&'a str, NonZeroU32),
    Grant(AbilityGrant),
}

impl Entry {
    pub fn call(&self) -> Result<Call<'_>, String> {
        let level = self.level.unwrap_or(NonZeroU32::MIN);
        match (&self.apply, &self.grant) {
            (Some(effect), None) if self.input.is_none() && self.ungrant_at.is_none() => {
                Ok(Call::Apply(effect, level))
            }
            (None, Some(ability)) if self.remove_at.is_none() => {
                let input = self.input.as_deref().map(InputId::of);
                let ability = AbilityId::of(ability);
                Ok(Call::Grant(AbilityGrant {
                    ability,
                    level,
                    input,
                }))
            }
            _ => Err("an entry has fields that don't fit together".into()),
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
}

impl World {
    /// Required if something draws from it, so that no scenario depends on a seed of our choice.
    pub fn seed(&self) -> Result<u64, String> {
        match &self.seed {
            Some(seed) => seed.parse().map_err(|e| format!("the seed {seed}: {e}")),
            None if self.effects.iter().any(|e| !e.executions.is_empty()) => {
                Err("an effect draws, but the world has no seed".into())
            }
            None => Ok(0),
        }
    }

    pub fn content(self) -> Result<Content, String> {
        let bound = |json: Option<NumberOr<String>>| {
            json.map(|b| match b {
                NumberOr::Number(value) => Bound::Value(value),
                NumberOr::Other(name) => Bound::Attribute(AttributeId::of(&name)),
            })
        };
        let controller = ControllerDef {
            name: CONTROLLER.into(),
            attributes: self
                .attributes
                .into_iter()
                .map(|a| AttributeDef {
                    name: a.name,
                    base: a.base_value,
                    min: bound(a.min),
                    max: bound(a.max),
                })
                .collect(),
            abilities: grants(self.grants),
            owned_tags: self.owned_tags.iter().map(|n| Tag::new(n)).collect(),
        };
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
            controllers: vec![controller],
            curves,
        })
        .map_err(|e| e.to_string())
    }
}
