//! The authority of model `async`, over `kepler_ugas::validation`.
//!
//! A fixture names an ability and a cost per request, and UGAS puts both, with the timeout, in the
//! ability. So each (name, cost, timeout) is an ability of its own, as the README allows. Those of
//! one name share a cooldown, which grants `Cooldown.N<n>` and doesn't expire. Each one requires
//! asynchronous validation, owns the tag `Owned.V<v>`, and waits for ever once it commits, so it
//! runs until it is cancelled or ungranted.
//!
//! The requirements of `change` are effects: one sets Fuel, one grants the tag that blocks every
//! ability, one grants the tag that makes every cooldown fail and with it the commit, and one grants
//! all abilities. `granted: false` removes that one, which takes the grants back together.

use kepler_ecs::{Entity, World};
use kepler_ugas::content::{
    AbilityDef, AbilityGrant, AsyncValidation, AttributeDef, AttributeSet, Content, ControllerDef,
    Definitions, Duration, EffectDef, Magnitude, Modifier, Operation, Tag, Task,
};
use kepler_ugas::validation::{self, AttemptId, Outcome, Refused, Request, Started};
use kepler_ugas::{
    AbilityEventKind, AbilityId, AttributeId, ControllerId, EffectId, EffectSpec, Events,
    GrantHandle, Handle, TagId, view,
};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::adapter::{Failure, arg, error, unsupported, whole};
use crate::corpus::RESOURCE;

const BLOCKED: &str = "State.Blocked";
const COMMIT_FAILS: &str = "State.CommitFails";

/// One ability of a fixture.
#[derive(Clone, Debug, PartialEq)]
struct Variant {
    name: String,
    cost: f64,
    timeout: f64,
}

fn outcome_name(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Accepted => "Accepted",
        Outcome::Rejected => "Rejected",
        Outcome::Cancelled => "Cancelled",
    }
}

pub struct Authority {
    world: World,
    gc: Entity,
    names: Vec<String>,
    variants: Vec<Variant>,
    default_timeout: f64,
    /// The effect that sets Fuel to each value of a `change`.
    fuel: Vec<(f64, EffectId)>,
    /// The instances that hold a requirement, by effect name.
    held: BTreeMap<&'static str, Handle>,
    /// The grant of each variant, the last one it had.
    grants: Vec<GrantHandle>,
    /// Attempt IDs in the order they came, so their number is their index.
    ids: Vec<String>,
    /// Committed attempts, in commit order.
    commits: Vec<String>,
    /// The accepted attempt of each grant, which may still run.
    running: BTreeMap<GrantHandle, String>,
    now: u64,
    trace: Vec<String>,
}

impl Authority {
    pub fn new(fixture: &Value) -> Result<Self, Failure> {
        let initial = &fixture["initial"];
        let setting = |name: &str| arg(initial, name);
        let fuel = setting(RESOURCE).and_then(Value::as_f64).unwrap_or(100.0);
        let default_timeout = setting("default_timeout").and_then(Value::as_f64);
        let default_timeout = default_timeout.unwrap_or(validation::DEFAULT_TIMEOUT_MS);
        let max = setting("max_requests").and_then(whole).unwrap_or(64);
        let max = u32::try_from(max).map_err(unsupported)?;
        let mut names: Vec<String> = vec![];
        let mut variants: Vec<Variant> = vec![];
        let mut values: Vec<f64> = vec![];
        for step in fixture["steps"].as_array().into_iter().flatten() {
            let args = &step["args"];
            match step["op"].as_str() {
                Some("start") => {
                    let variant = variant(args, default_timeout)?;
                    if !names.contains(&variant.name) {
                        names.push(variant.name.clone());
                    }
                    if !variants.contains(&variant) {
                        variants.push(variant);
                    }
                }
                Some("change") => {
                    if let Some(value) = arg(args, RESOURCE).and_then(Value::as_f64)
                        && !values.contains(&value)
                    {
                        values.push(value);
                    }
                }
                _ => {}
            }
        }
        let content = content(&names, &variants, &values, fuel)?;
        let mut world = World::new();
        kepler_ugas::install(&mut world, Arc::new(content));
        let gc = world.spawn();
        let added = kepler_ugas::add_controller(&mut world, gc, ControllerId::of("Owner"), 1);
        added.expect("the content has the controller");
        assert!(validation::connect(&mut world, gc, max));
        let fuel = values.iter().enumerate();
        let fuel = fuel.map(|(n, v)| (*v, EffectId::of(&format!("Fuel{n}"))));
        let mut authority = Self {
            world,
            gc,
            names,
            variants,
            default_timeout,
            fuel: fuel.collect(),
            held: BTreeMap::new(),
            grants: vec![],
            ids: vec![],
            commits: vec![],
            running: BTreeMap::new(),
            now: 0,
            trace: vec![],
        };
        authority.hold("Grants", true);
        Ok(authority)
    }

    pub fn step(&mut self, op: &str, args: &Value) -> Result<(), Failure> {
        let result = match op {
            "start" => self.start(args),
            "resolve" => {
                let id = self.id(args);
                let ok = arg(args, "ok").and_then(Value::as_bool) != Some(false);
                validation::resolve(&mut self.world, self.gc, id, ok, self.now);
                Ok(())
            }
            "cancel" => {
                let id = self.id(args);
                validation::cancel(&mut self.world, self.gc, id);
                Ok(())
            }
            "advance" => self.advance(args),
            "change" => self.change(args),
            "observe" => Ok(()),
            other => Err(unsupported(format!("the operation `{other}`"))),
        };
        self.follow();
        result
    }

    /// The number of an attempt ID. One the fixture never started gets one too: the runtime knows
    /// nothing of it.
    fn id(&mut self, args: &Value) -> AttemptId {
        let name = arg(args, "id").and_then(Value::as_str).unwrap_or_default();
        let at = self
            .ids
            .iter()
            .position(|id| id == name)
            .unwrap_or_else(|| {
                self.ids.push(name.to_owned());
                self.ids.len() - 1
            });
        AttemptId(at as u64)
    }

    fn name(&self, id: AttemptId) -> String {
        self.ids[usize::try_from(id.0).expect("an index")].clone()
    }

    fn start(&mut self, args: &Value) -> Result<(), Failure> {
        let variant = variant(args, self.default_timeout)?;
        let at = self.variants.iter().position(|v| *v == variant);
        let at = at.expect("every request has an ability");
        let id = self.id(args);
        let request = Request {
            id,
            grant: self.grants[at],
            target: None,
            seed: None,
        };
        match validation::start(&mut self.world, self.gc, &request, self.now) {
            Ok(Started::Rejected(_)) => self.trace.push(format!("rejected:{}", self.name(id))),
            Ok(Started::Pending | Started::Repeated(_)) => {}
            Ok(Started::Accepted) => return Err(unsupported("a synchronous ability")),
            Err(why @ (Refused::IdentityReused | Refused::BudgetExhausted)) => {
                return Err(error(why));
            }
            Err(Refused::NoController) => unreachable!("the GC has a controller"),
        }
        Ok(())
    }

    fn advance(&mut self, args: &Value) -> Result<(), Failure> {
        let millis = arg(args, "milliseconds")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        if millis < 0.0 {
            return Err(error("time cannot move backwards"));
        }
        let millis = whole(&json!(millis)).ok_or_else(|| unsupported("a fraction of a ms"))?;
        self.now += millis;
        if arg(args, "fire_timers").and_then(Value::as_bool) != Some(false) {
            validation::expire(&mut self.world, self.now);
        }
        Ok(())
    }

    fn change(&mut self, args: &Value) -> Result<(), Failure> {
        for key in args.as_object().into_iter().flat_map(Map::keys) {
            let known = [RESOURCE, "blocked", "granted", "commit_fails"];
            if !known.contains(&key.as_str()) {
                return Err(unsupported(format!("the requirement `{key}`")));
            }
        }
        if let Some(value) = arg(args, RESOURCE).and_then(Value::as_f64) {
            let set = self.fuel.iter().find(|(v, _)| *v == value);
            let set = set.expect("every Fuel has an effect").1;
            let applied = kepler_ugas::apply(&mut self.world, self.gc, EffectSpec::new(set));
            applied.map_err(|e| unsupported(format!("{e:?}")))?;
        }
        for (key, effect) in [
            ("blocked", "Block"),
            ("granted", "Grants"),
            ("commit_fails", "Fail"),
        ] {
            if let Some(on) = arg(args, key).and_then(Value::as_bool) {
                self.hold(effect, on);
            }
        }
        Ok(())
    }

    /// Applies an infinite effect, or removes it.
    fn hold(&mut self, effect: &'static str, on: bool) {
        match (self.held.get(effect).copied(), on) {
            (None, true) => {
                let spec = EffectSpec::new(EffectId::of(effect));
                let applied = kepler_ugas::apply(&mut self.world, self.gc, spec);
                let handle = applied.expect("the requirement applies").handle;
                self.held.insert(effect, handle);
            }
            (Some(handle), false) => {
                let removed = kepler_ugas::remove(&mut self.world, self.gc, handle);
                assert_eq!(removed, Ok(true));
                self.held.remove(effect);
            }
            _ => {}
        }
        if effect == "Grants" && on {
            let gc = view(&self.world, self.gc).expect("the GC exists");
            self.grants = (0..self.variants.len())
                .map(|v| {
                    let ability = AbilityId::of(&format!("V{v}"));
                    let grant = gc.grants().iter().find(|g| g.ability == ability);
                    grant.expect("the effect grants every ability").handle
                })
                .collect();
        }
    }

    /// Takes the events of the step into the trace.
    fn follow(&mut self) {
        let events = self.world.resource_mut::<Events>().take_abilities();
        for event in events {
            match event.kind {
                AbilityEventKind::Pending(id) => {
                    self.trace.push(format!("pending:{}", self.name(id)));
                }
                AbilityEventKind::Resolved(id, outcome) => {
                    let name = self.name(id);
                    if outcome == Outcome::Accepted {
                        self.commits.push(name.clone());
                        self.running.insert(event.grant, name.clone());
                    }
                    let outcome = outcome_name(outcome).to_lowercase();
                    self.trace.push(format!("{outcome}:{name}"));
                }
                AbilityEventKind::Cancelled => {
                    if let Some(name) = self.running.get(&event.grant) {
                        self.trace.push(format!("ended:{name}"));
                    }
                }
                _ => {}
            }
        }
    }

    pub fn observe(&self) -> Value {
        let gc = view(&self.world, self.gc).expect("the GC exists");
        let active: BTreeMap<&str, GrantHandle> = self
            .running
            .iter()
            .filter(|(grant, _)| gc.is_active(**grant))
            .map(|(grant, name)| (&name[..], *grant))
            .collect();
        let mut pending: Vec<String> = validation::pending(&self.world, self.gc)
            .into_iter()
            .map(|id| self.name(id))
            .collect();
        pending.sort();
        let mut terminal = Map::new();
        for (n, name) in self.ids.iter().enumerate() {
            if let Some(outcome) = validation::outcome(&self.world, self.gc, AttemptId(n as u64)) {
                terminal.insert(name.clone(), json!(outcome_name(outcome)));
            }
        }
        let mut cooldowns: Vec<&str> = (0..self.names.len())
            .filter(|n| gc.tag_count(TagId::of(&format!("Cooldown.N{n}"))) > 0)
            .map(|n| &self.names[n][..])
            .collect();
        cooldowns.sort_unstable();
        let tags: Vec<&str> = active
            .iter()
            .filter(|(_, grant)| {
                let at = self.grants.iter().position(|g| g == *grant);
                at.is_some_and(|v| gc.tag_count(TagId::of(&format!("Owned.V{v}"))) > 0)
            })
            .map(|(name, _)| *name)
            .collect();
        json!({
            RESOURCE: gc.current(AttributeId::of("Fuel")),
            "now": self.now,
            "commits": self.commits,
            "pending": pending,
            "active": active.keys().collect::<Vec<_>>(),
            "terminal": terminal,
            "cooldowns": cooldowns,
            "tags": tags,
            "trace": self.trace,
        })
    }
}

/// The ability that a `start` names.
fn variant(args: &Value, default_timeout: f64) -> Result<Variant, Failure> {
    let name = arg(args, "ability")
        .and_then(Value::as_str)
        .unwrap_or("Spell");
    let cost = arg(args, "cost").and_then(Value::as_f64).unwrap_or(10.0);
    let timeout = arg(args, "timeout").and_then(Value::as_f64);
    if timeout.is_some_and(|t| !(t.is_finite() && t > 0.0)) {
        return Err(error("invalid timeout"));
    }
    Ok(Variant {
        name: name.to_owned(),
        cost,
        timeout: timeout.unwrap_or(default_timeout),
    })
}

fn content(
    names: &[String],
    variants: &[Variant],
    fuel: &[f64],
    initial: f64,
) -> Result<Content, Failure> {
    let to_fuel = |operation, magnitude| Modifier {
        attribute: AttributeId::of("Fuel"),
        operation,
        magnitude: Magnitude::Value(magnitude),
        channel: None,
    };
    let infinite = |name: &str, tag: &str| EffectDef {
        name: name.into(),
        duration: Duration::Infinite,
        granted_tags: vec![Tag::new(tag)],
        ..EffectDef::default()
    };
    let mut effects = vec![infinite("Block", BLOCKED), infinite("Fail", COMMIT_FAILS)];
    for (n, value) in fuel.iter().enumerate() {
        effects.push(EffectDef {
            name: format!("Fuel{n}"),
            modifiers: vec![to_fuel(Operation::Override, *value)],
            ..EffectDef::default()
        });
    }
    for n in 0..names.len() {
        effects.push(EffectDef {
            // A commit fails while this tag is held: its cooldown can't be applied.
            blocked_tags: vec![TagId::of(COMMIT_FAILS)],
            ..infinite(&format!("Cooldown{n}"), &format!("Cooldown.N{n}"))
        });
    }
    let mut abilities = vec![];
    for (v, variant) in variants.iter().enumerate() {
        effects.push(EffectDef {
            name: format!("Cost{v}"),
            modifiers: vec![to_fuel(Operation::Add, -variant.cost)],
            ..EffectDef::default()
        });
        let n = names
            .iter()
            .position(|n| *n == variant.name)
            .expect("named");
        abilities.push(AbilityDef {
            name: format!("V{v}"),
            blocked_tags: vec![TagId::of(BLOCKED)],
            owned_tags: vec![Tag::new(&format!("Owned.V{v}"))],
            cost: Some(EffectId::of(&format!("Cost{v}"))),
            cooldown: Some(EffectId::of(&format!("Cooldown{n}"))),
            // The fixture's clock never moves the simulation, so this wait never ends.
            tasks: vec![Task::WaitDelay(1.0)],
            async_validation: Some(AsyncValidation {
                required: true,
                timeout_ms: Some(variant.timeout),
                ..AsyncValidation::default()
            }),
            ..AbilityDef::default()
        });
    }
    let grants = (0..variants.len()).map(|v| AbilityGrant::new(AbilityId::of(&format!("V{v}"))));
    effects.push(EffectDef {
        name: "Grants".into(),
        duration: Duration::Infinite,
        granted_abilities: grants.collect(),
        ..EffectDef::default()
    });
    let owner = ControllerDef {
        name: "Owner".into(),
        attribute_sets: vec![AttributeSet {
            name: "Pool".into(),
            attributes: vec![AttributeDef {
                name: "Fuel".into(),
                base: initial,
                min: None,
                max: None,
            }],
        }],
        ..ControllerDef::default()
    };
    let definitions = Definitions {
        effects,
        abilities,
        controllers: vec![owner],
        ..Definitions::default()
    };
    let content = Content::new(definitions).map_err(|e| unsupported(format!("{e:?}")))?;
    if let Some(warning) = content.warnings().first() {
        return Err(unsupported(format!("{warning:?}")));
    }
    Ok(content)
}
