//! Reads a scenario. What the runtime can't do yet is an error, never ignored.

use kepler_ugas::content::{
    AttributeDef, Bound, Content, ControllerDef, Duration, EffectDef, ExecutionPolicy, Magnitude,
    Modifier, Operation, OverflowPolicy, Period, Tag,
};
use kepler_ugas::{AttributeId, TagId};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::BTreeSet;
use std::num::NonZeroU32;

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
    owned_tags: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub at: f64,
    pub apply: String,
    pub id: Option<String>,
    pub level: Option<NonZeroU32>,
    pub remove_at: Option<f64>,
    #[serde(rename = "comment")]
    _comment: Option<String>,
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
    duration_policy: String,
    duration: Option<NumberOr<Curve>>,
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
    magnitude: NumberOr<Curve>,
    channel: Option<String>,
}

/// `World` refuses `curves`, so a curve that is named here doesn't exist.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Curve {
    r#type: String,
    curve: String,
    #[serde(rename = "value")]
    _value: Option<f64>,
}

fn magnitude(json: NumberOr<Curve>) -> Result<Magnitude, String> {
    match json {
        NumberOr::Number(value) => Ok(Magnitude::Value(value)),
        NumberOr::Other(c) if c.r#type == "ScalableFloat" => Ok(Magnitude::Unresolved(c.curve)),
        NumberOr::Other(c) => Err(format!("not supported: a magnitude of type {}", c.r#type)),
    }
}

fn effect(json: Effect) -> Result<EffectDef, String> {
    let unknown = |what: &str| Err(format!("not supported: {what}"));
    let duration = match (json.duration_policy.as_str(), json.duration) {
        ("Instant", None) => Duration::Instant,
        ("Infinite", None) => Duration::Infinite,
        ("HasDuration", Some(length)) => Duration::HasDuration(magnitude(length)?),
        (policy, _) => return unknown(policy),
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
            owned_tags: self.owned_tags.iter().map(|n| Tag::new(n)).collect(),
        };
        let effects = self
            .effects
            .into_iter()
            .map(effect)
            .collect::<Result<_, _>>()?;
        Content::new(effects, vec![controller]).map_err(|e| e.to_string())
    }
}
