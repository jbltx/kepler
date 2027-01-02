//! An owning client of model `prediction`, over `kepler_ugas::prediction`.
//!
//! A node of the model is an ability of its own: its cost is an instant effect on Fuel, its cooldown
//! grants `Cooldown.L<n>`, and it owns `Owned.L<n>` while it runs, which is until it is cancelled,
//! where `L<n>` stands for the node's `Base:Sub` label. A server effect of an update is an effect that
//! grants `Server.L<n>`. The State of an update comes from a world of the same content, where the
//! authority applies what the update lists, in its order. A tag there of a node that the client sent
//! in this epoch is that node's activation, which still runs, so a State can run a node that the
//! client cancelled. Any other tag is an effect that grants `Owned.L<n>`. The State's tags come
//! before those of the speculation.
//!
//! With `local_failure`, the last node of the request then applies `Fail`, whose calculation only the
//! authority can run: the client unwinds the node, which is the failure after partial work that this
//! runtime has (UGAS §13.4). With `late_nonpredictable`, every node does: the dependency is found
//! after commit, and the request is unwound.
//!
//! A node's `draws` are raw words of its activation stream, which the runtime keys by the request's
//! Seed and the node's Sub (§9.5 rule 3). The runtime's abilities draw only to seed their effects, so
//! the adapter draws them itself, from the key that the runtime holds, for each node that the
//! runtime's journal keeps: the `rolls`.
//!
//! A node with a `target` first applies `Hit` to a second GC, which the client doesn't own: the
//! client shows that as an overlay. With `authority_only` it applies `Decree`, which only the
//! authority applies.
//!
//! The periodic effect of `period_ms` is `Tick`, an infinite effect that adds [`TICK_RESOURCE`] to Fuel at
//! each execution. The client has it from time 0. A frame ends with what is due at its end done, so
//! a tick at the end of a frame is in the observation after it. With `tick_draws`, its calculation
//! draws that many raw words from the instance's stream at each execution. The adapter starts that
//! stream as that of (`tick_seed`, Sub 0) through a save document, and sets it in a State, or leaves
//! it out, through the State's serialized form.
//!
//! Local and simulated time are counted in microseconds, so a fixture may give a fraction of a ms.

use kepler_ecs::{Entity, World};
use kepler_math::Pcg32;
use kepler_ugas::content::{
    AbilityDef, AbilityGrant, AttributeDef, AttributeSet, Calculation, Change, Content,
    ControllerDef, Definitions, Duration, EffectDef, Magnitude, Modifier, Operation, Period, Tag,
    Task,
};
use kepler_ugas::prediction::{
    self, Declined, GroupOutcome, Limits, Node, Reconciled, Submission, Update,
};
use kepler_ugas::save::{self, Digits, SavedStream};
use kepler_ugas::{AbilityId, AttributeId, ControllerId, EffectId, EffectSpec, TagId, Time, view};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::compare::same;
use crate::corpus::{RESOURCE, TICK_RESOURCE};

/// Why a step failed: an error of the model, or something this runtime can't do yet.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Error(String),
    Unsupported(String),
}

pub fn error(why: impl ToString) -> Failure {
    Failure::Error(why.to_string())
}

pub fn unsupported(why: impl ToString) -> Failure {
    Failure::Unsupported(why.to_string())
}

/// A whole number that a fixture may spell `5`, `5.0` or `5e0`.
pub fn whole(value: &Value) -> Option<u64> {
    let number = value.as_f64()?;
    (number >= 0.0 && number.fract() == 0.0 && number <= 9_007_199_254_740_992.0)
        .then_some(number as u64)
}

pub fn arg<'a>(args: &'a Value, name: &str) -> Option<&'a Value> {
    args.get(name).filter(|v| !v.is_null())
}

fn flag(args: &Value, name: &str) -> bool {
    arg(args, name).and_then(Value::as_bool).unwrap_or(false)
}

fn label(node: &Value, base: &Value) -> Result<String, Failure> {
    let base = whole(base).ok_or_else(|| unsupported("a Base that isn't a whole number"))?;
    let sub = node.get("sub").and_then(whole);
    let sub = sub.ok_or_else(|| unsupported("a Sub that isn't a whole number"))?;
    Ok(format!("{base}:{sub}"))
}

/// The seed of §13.4: unsigned decimal text up to 2^64−1. Anything else is no seed.
fn seed(args: &Value) -> Option<u64> {
    let text = arg(args, "seed").map_or(Some("42"), Value::as_str)?;
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| text.parse().ok()).flatten()
}

/// What makes two submits one request (README, Request identity): the payload with its defaults.
fn payload(args: &Value) -> Value {
    let nodes = arg(args, "nodes").and_then(Value::as_array);
    let nodes: Vec<Value> = nodes
        .into_iter()
        .flatten()
        .map(|node| {
            json!({
                "sub": node.get("sub"),
                "parent": node.get("parent"),
                "cost": node.get("cost"),
                "target": node.get("target"),
                "authority_only": flag(node, "authority_only"),
                "blocked_by": arg(node, "blocked_by").cloned().unwrap_or(json!([])),
                "draws": arg(node, "draws").cloned().unwrap_or(json!(0)),
            })
        })
        .collect();
    json!({
        "nodes": nodes,
        "predictable": arg(args, "predictable").cloned().unwrap_or(json!(true)),
        "local_failure": flag(args, "local_failure"),
        "late_nonpredictable": flag(args, "late_nonpredictable"),
        "seed": arg(args, "seed").cloned().unwrap_or(json!("42")),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Cooldown,
    Owned,
    Server,
}

/// What makes a node's ability: its key, its cost, the labels that block it, what it applies to its
/// target and whether it fails.
type Ability = (String, f64, Vec<String>, Option<&'static str>, bool);

/// The content of one fixture, and what its names mean.
struct Names {
    content: Arc<Content>,
    /// `Base:Sub` labels, and the server effect names, by number.
    labels: Vec<String>,
    /// The ability of each node payload.
    abilities: Vec<(String, AbilityId)>,
    /// The effect that sets Fuel to each value of an update.
    fuel: Vec<(f64, EffectId)>,
    /// The period of `Tick`, in milliseconds, if the fixture has one.
    period: Option<f64>,
    /// Whether `Tick` draws, and so has a stream.
    tick_draws: bool,
}

/// The periodic effect.
const TICK: &str = "Tick";

/// The effect that sets Fuel's base to more than any cost, so that the authority's activations
/// restart without a check of what they paid long ago.
const CREDIT: &str = "Credit";

/// How long a node's activation waits, in seconds: longer than any fixture.
const RUNS: f64 = 1e9;

/// The periodic effect of a fixture: its period and what it adds to Fuel, if it has one.
#[derive(Clone, Copy)]
struct Ticking {
    millis: f64,
    fuel: f64,
    /// The raw words that each execution draws.
    draws: u64,
}

fn effect_name(kind: Kind, n: usize) -> String {
    format!("{kind:?}{n}")
}

fn tag_name(kind: Kind, n: usize) -> String {
    format!("{kind:?}.L{n}")
}

/// The key of a node's ability: its label, what its check reads, what it applies to its target and
/// whether it fails.
fn node_key(label: &str, node: &Value, fails: bool) -> String {
    let cost = node.get("cost").and_then(Value::as_f64).unwrap_or(0.0);
    let blocked = arg(node, "blocked_by").cloned().unwrap_or(json!([]));
    let hit = hit(node);
    format!("{label}|{cost}|{blocked}|{hit:?}|{fails}")
}

/// Whether node `sub` of a request fails after it started: the last node of one with
/// `local_failure` (README: an adapter may attach the failure there), and every node of one with
/// `late_nonpredictable`.
fn fails(args: &Value, sub: usize) -> bool {
    let nodes = arg(args, "nodes").and_then(Value::as_array);
    let last = nodes.is_some_and(|n| sub + 1 == n.len());
    flag(args, "late_nonpredictable") || flag(args, "local_failure") && last
}

/// How many raw words a node draws each time it is applied.
fn draws(node: &Value) -> Option<u64> {
    arg(node, "draws").map_or(Some(0), whole)
}

/// A calculation that draws this many raw words from the stream of its instance, and changes
/// nothing: the periodic effect's draws.
#[derive(Debug)]
struct Draws(u64);

impl Calculation for Draws {
    fn execute(&self, random: &mut Pcg32) -> Vec<Change> {
        for _ in 0..self.0 {
            random.next_u32();
        }
        vec![]
    }
}

/// A stream as the corpus writes it: `{state, increment, draws}`, with the two numbers as text.
fn stream_json(stream: &Pcg32) -> Value {
    json!({
        "state": stream.state().to_string(),
        "increment": stream.increment().to_string(),
        "draws": stream.draws(),
    })
}

fn stream_of_json(value: &Value) -> Result<Pcg32, Failure> {
    let text = |name: &str| value[name].as_str().and_then(|t| t.parse::<u64>().ok());
    let parts = (text("state"), text("increment"), whole(&value["draws"]));
    let (Some(state), Some(increment), Some(draws)) = parts else {
        return Err(unsupported(format!("the stream {value}")));
    };
    Pcg32::from_parts(state, increment, draws).ok_or_else(|| unsupported("an even increment"))
}

/// A calculation that only the authority can run (UGAS §9.5 rule 4). A node that runs one on the
/// client fails after its partial work, which is unwound (§13.4): `local_failure`.
#[derive(Debug)]
struct Unknowable;

impl Calculation for Unknowable {
    fn execute(&self, _: &mut Pcg32) -> Vec<Change> {
        vec![]
    }

    fn predictable(&self) -> bool {
        false
    }
}

/// The effect that a node with a `target` applies to it: `Hit`, or `Decree` that only the authority
/// applies.
fn hit(node: &Value) -> Option<&'static str> {
    arg(node, "target").map(|_| {
        if flag(node, "authority_only") {
            DECREE
        } else {
            HIT
        }
    })
}

/// The effects of a node on its target.
const HIT: &str = "Hit";
const DECREE: &str = "Decree";
/// The effect that makes a node with `local_failure` fail.
const FAIL: &str = "Fail";

impl Names {
    fn number(&self, label: &str) -> Option<usize> {
        self.labels.iter().position(|l| l == label)
    }

    fn new(fixture: &Value, initial_fuel: f64, ticking: Option<Ticking>) -> Result<Self, Failure> {
        let mut labels: Vec<String> = vec![];
        let mut keys: Vec<Ability> = vec![];
        let mut fuel: Vec<f64> = vec![];
        let add = |labels: &mut Vec<String>, label: &str| {
            if !labels.iter().any(|l| l == label) {
                labels.push(label.to_owned());
            }
        };
        let steps = fixture["steps"].as_array().into_iter().flatten();
        for step in steps {
            let args = &step["args"];
            match step["op"].as_str() {
                Some("submit") => {
                    for (sub, node) in arg(args, "nodes")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .enumerate()
                    {
                        let label = label(node, &args["base"])?;
                        add(&mut labels, &label);
                        let blocked: Vec<String> = arg(node, "blocked_by")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(|l| l.as_str().map(str::to_owned))
                            .collect();
                        for b in &blocked {
                            add(&mut labels, b);
                        }
                        let fails = fails(args, sub);
                        let key = node_key(&label, node, fails);
                        if !keys.iter().any(|(k, ..)| *k == key) {
                            let cost = node.get("cost").and_then(Value::as_f64).unwrap_or(0.0);
                            keys.push((key, cost, blocked, hit(node), fails));
                        }
                    }
                }
                Some("update") => {
                    let state = &args["state"];
                    for field in ["cooldowns", "tags", "effects"] {
                        let names = state[field].as_array().into_iter().flatten();
                        for name in names.filter_map(Value::as_str) {
                            add(&mut labels, name);
                        }
                    }
                    if let Some(value) = state[RESOURCE].as_f64()
                        && !fuel.contains(&value)
                    {
                        fuel.push(value);
                    }
                }
                _ => {}
            }
        }
        let mut effects = vec![];
        for n in 0..labels.len() {
            for kind in [Kind::Cooldown, Kind::Owned, Kind::Server] {
                effects.push(EffectDef {
                    name: effect_name(kind, n),
                    duration: Duration::Infinite,
                    granted_tags: vec![Tag::new(&tag_name(kind, n))],
                    ..EffectDef::default()
                });
            }
        }
        let to_fuel = |operation, magnitude| Modifier {
            attribute: AttributeId::of("Fuel"),
            operation,
            magnitude: Magnitude::Value(magnitude),
            channel: None,
        };
        for (n, value) in fuel.iter().enumerate() {
            effects.push(EffectDef {
                name: format!("Fuel{n}"),
                modifiers: vec![to_fuel(Operation::Override, *value)],
                ..EffectDef::default()
            });
        }
        if let Some(ticking) = ticking {
            effects.push(EffectDef {
                name: TICK.into(),
                duration: Duration::Infinite,
                period: Some(Period {
                    seconds: ticking.millis / 1000.0,
                    execute_on_application: false,
                }),
                modifiers: vec![to_fuel(Operation::Add, ticking.fuel)],
                calculations: if ticking.draws == 0 {
                    vec![]
                } else {
                    vec![Arc::new(Draws(ticking.draws))]
                },
                ..EffectDef::default()
            });
        }
        effects.push(EffectDef {
            name: CREDIT.into(),
            modifiers: vec![to_fuel(Operation::Override, f64::MAX)],
            ..EffectDef::default()
        });
        effects.push(EffectDef {
            name: HIT.into(),
            ..EffectDef::default()
        });
        effects.push(EffectDef {
            name: FAIL.into(),
            calculations: vec![Arc::new(Unknowable)],
            ..EffectDef::default()
        });
        effects.push(EffectDef {
            name: DECREE.into(),
            effect_tags: vec![Tag::new("Gameplay.Effect.AuthoritativeOnly")],
            ..EffectDef::default()
        });
        let mut abilities = vec![];
        let mut named = vec![];
        for (n, (key, cost, blocked, hit, fails)) in keys.iter().enumerate() {
            let label = key.split('|').next().unwrap_or_default();
            let own = labels.iter().position(|l| l == label).unwrap_or_default();
            effects.push(EffectDef {
                name: format!("Cost{n}"),
                modifiers: vec![to_fuel(Operation::Add, -cost)],
                ..EffectDef::default()
            });
            let mut blocked_tags = vec![];
            for b in blocked {
                let b = labels.iter().position(|l| l == b).unwrap_or_default();
                for kind in [Kind::Cooldown, Kind::Owned, Kind::Server] {
                    blocked_tags.push(TagId::of(&tag_name(kind, b)));
                }
            }
            let name = format!("Node{n}");
            abilities.push(AbilityDef {
                name: name.clone(),
                blocked_tags,
                cost: Some(EffectId::of(&format!("Cost{n}"))),
                cooldown: Some(EffectId::of(&effect_name(Kind::Cooldown, own))),
                owned_tags: vec![Tag::new(&tag_name(Kind::Owned, own))],
                // It runs until a cancel: the model's activations don't end.
                tasks: hit
                    .map(|hit| Task::ApplyEffectToTarget {
                        effect: EffectId::of(hit),
                        max_range: None,
                        affiliation: None,
                        require: vec![],
                        exclude: vec![],
                    })
                    .into_iter()
                    .chain(fails.then(|| Task::ApplyEffectToOwner(EffectId::of(FAIL))))
                    .chain([Task::WaitDelay(RUNS)])
                    .collect(),
                ..AbilityDef::default()
            });
            named.push((key.clone(), AbilityId::of(&name)));
        }
        let client = ControllerDef {
            name: "Client".into(),
            attribute_sets: vec![AttributeSet {
                name: "Pool".into(),
                attributes: vec![AttributeDef {
                    name: "Fuel".into(),
                    base: initial_fuel,
                    min: None,
                    max: None,
                }],
            }],
            abilities: named.iter().map(|(_, id)| AbilityGrant::new(*id)).collect(),
            ..ControllerDef::default()
        };
        let definitions = Definitions {
            effects,
            abilities,
            controllers: vec![client],
            ..Definitions::default()
        };
        let content = Content::new(definitions).map_err(|e| unsupported(format!("{e:?}")))?;
        let fuel = fuel
            .iter()
            .enumerate()
            .map(|(n, v)| (*v, EffectId::of(&format!("Fuel{n}"))))
            .collect();
        Ok(Self {
            content: Arc::new(content),
            labels,
            abilities: named,
            fuel,
            period: ticking.map(|t| t.millis),
            tick_draws: ticking.is_some_and(|t| t.draws != 0),
        })
    }

    /// One world with the owning GC and the GC of every `target`, which the client doesn't own.
    fn world(&self) -> (World, Entity, Entity) {
        let mut world = World::new();
        kepler_ugas::install(&mut world, self.content.clone());
        prediction::install(&mut world);
        let [gc, other] = [(); 2].map(|()| {
            let entity = world.spawn();
            let added =
                kepler_ugas::add_controller(&mut world, entity, ControllerId::of("Client"), 1);
            added.expect("the content has the controller");
            entity
        });
        (world, gc, other)
    }

    fn kind_of(&self, effect: EffectId) -> Option<(Kind, &str)> {
        (0..self.labels.len()).find_map(|n| {
            [Kind::Cooldown, Kind::Owned, Kind::Server]
                .into_iter()
                .find(|kind| EffectId::of(&effect_name(*kind, n)) == effect)
                .map(|kind| (kind, &self.labels[n][..]))
        })
    }
}

/// The owning client of one GC, as the model's README defines it.
pub struct Client {
    names: Names,
    world: World,
    gc: Entity,
    /// The GC of every `target`.
    other: Entity,
    owner: String,
    epoch: u64,
    last_base: u32,
    /// The payload of each Base sent in this epoch.
    sent: BTreeMap<u32, Value>,
    /// Local monotonic time, in microseconds.
    micros: u64,
    /// Simulation time, in microseconds.
    simulated: u64,
    /// The simulation time at the end of each frame, from frame 0, in microseconds.
    frames: Vec<u64>,
    /// The frame of each Base sent in this epoch.
    sent_in: BTreeMap<u32, usize>,
    /// The Subs of each Base that the speculation applied, until a replay drops them.
    applied: BTreeMap<u32, Vec<u16>>,
    /// The tags of the State that the last installed update gave, in its order.
    listed: Vec<String>,
    trace: Vec<String>,
}

fn time(micros: u64) -> Time {
    Time::from_seconds(micros as f64 / 1e6).expect("a time is finite")
}

/// A fixture's milliseconds in microseconds, if that is a whole number. The product has binary
/// residue: 1.001 ms is 1000.9999999999999 µs. A few ulps of it are no fraction of a µs.
fn micros(millis: f64) -> Result<u64, Failure> {
    let micros = millis * 1000.0;
    let rounded = micros.round();
    let residue = (micros - rounded).abs() <= 8.0 * f64::EPSILON * rounded.abs();
    let whole = whole(&json!(rounded)).filter(|_| residue);
    whole.ok_or_else(|| unsupported("a fraction of a µs"))
}

/// Starts the stream of the GC's `Tick` again as `stream`, through a save document.
fn restart_tick(world: &mut World, gc: Entity, stream: &Pcg32) -> Result<(), Failure> {
    let mut document = save::capture(world, gc, "gc").map_err(|e| unsupported(format!("{e:?}")))?;
    let tick = document
        .active_effects
        .iter_mut()
        .find(|r| r.effect_class == TICK);
    tick.ok_or_else(|| unsupported("a GC without its Tick"))?
        .stream = Some(SavedStream {
        profile: Pcg32::PROFILE.into(),
        state: Digits(stream.state()),
        increment: Digits(stream.increment()),
        draws: stream.draws(),
    });
    save::restore(world, gc, "gc", &document).map_err(|e| unsupported(format!("{e:?}")))
}

/// The serialized controller of a State, and the index of `Tick` among its running effects.
fn tick_in(state: &Value) -> Option<usize> {
    let tick = serde_json::to_value(EffectId::of(TICK)).ok()?;
    let running = state["controller"]["running"].as_array()?;
    running.iter().position(|r| r["effect"] == tick)
}

/// The stream of the GC's `Tick`, as the prediction State of the GC holds it.
fn tick_stream(world: &World, gc: Entity) -> Option<Pcg32> {
    let state = prediction::capture(world, gc)?;
    let state = serde_json::to_value(state).ok()?;
    let running = &state["controller"]["running"][tick_in(&state)?];
    serde_json::from_value(running["stream"].clone()).ok()
}

/// What is due at the end of a frame runs before the frame ends.
fn settle(world: &mut World) -> Result<(), Failure> {
    kepler_ugas::settle(world).map_err(error)
}

impl Client {
    pub fn new(fixture: &Value) -> Result<Self, Failure> {
        let initial = &fixture["initial"];
        let setting = |name: &str| arg(initial, name);
        let tick_draws = setting("tick_draws").map_or(Some(0), whole);
        let tick_draws = tick_draws.ok_or_else(|| unsupported("a fraction of a draw"))?;
        let tick_seed = seed(&json!({"seed": setting("tick_seed")}));
        let tick_seed = tick_seed.ok_or_else(|| unsupported("an invalid `tick_seed`"))?;
        let period = setting("period_ms").and_then(Value::as_f64).unwrap_or(0.0);
        let ticking = (period != 0.0).then(|| Ticking {
            millis: period,
            fuel: setting(TICK_RESOURCE)
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            draws: tick_draws,
        });
        let fuel = setting(RESOURCE).and_then(Value::as_f64).unwrap_or(100.0);
        let names = Names::new(fixture, fuel, ticking)?;
        let (mut world, gc, other) = names.world();
        if ticking.is_some() {
            let tick = EffectSpec::new(EffectId::of(TICK));
            let applied = kepler_ugas::apply(&mut world, gc, tick);
            applied.map_err(|e| unsupported(format!("{e:?}")))?;
            if tick_draws != 0 {
                restart_tick(&mut world, gc, &Pcg32::new(tick_seed, 0))?;
            }
        }
        let epoch = setting("epoch").and_then(whole).unwrap_or(1);
        let limit = |name: &str, default: u64| setting(name).and_then(whole).unwrap_or(default);
        let small =
            |name: &str, default: u64| u32::try_from(limit(name, default)).map_err(unsupported);
        let limits = Limits {
            max_requests: small("max_requests", 64)?,
            max_millis: limit("max_millis", 250) * 1000,
            max_frames: small("max_frames", 16)?,
            max_actions: small("max_actions", 8)?,
        };
        assert!(prediction::connect(&mut world, gc, epoch, limits));
        let owner = setting("owner").and_then(Value::as_str).unwrap_or("player");
        Ok(Self {
            names,
            world,
            gc,
            other,
            owner: owner.to_owned(),
            epoch,
            last_base: 0,
            sent: BTreeMap::new(),
            micros: 0,
            simulated: 0,
            frames: vec![0],
            sent_in: BTreeMap::new(),
            applied: BTreeMap::new(),
            listed: vec![],
            trace: vec![],
        })
    }

    pub fn step(&mut self, op: &str, args: &Value) -> Result<(), Failure> {
        match op {
            "submit" => self.submit(args),
            "advance" => self.advance(args),
            "update" => self.update(args),
            "receipt" => self.receipt(args),
            "cancel" => self.cancel(args),
            "reconnect" => self.reconnect(args),
            "observe" => Ok(()),
            other => Err(unsupported(format!("the operation `{other}`"))),
        }
    }

    fn submit(&mut self, args: &Value) -> Result<(), Failure> {
        let base = arg(args, "base").and_then(whole);
        let base = base.and_then(|b| u32::try_from(b).ok());
        let status = prediction::status(&self.world, self.gc).expect("the GC predicts");
        // Retired: the authority has answered it already.
        if base.is_some_and(|b| b <= status.watermark) {
            return Ok(());
        }
        let payload = payload(args);
        if let Some(known) = base.and_then(|b| self.sent.get(&b)) {
            return if same(known, &payload) {
                Ok(())
            } else {
                Err(error("request identity reused with different payload"))
            };
        }
        if base != self.last_base.checked_add(1) {
            return Err(error("invalid or exhausted Base"));
        }
        let base = base.expect("checked above");
        let nodes = arg(args, "nodes").and_then(Value::as_array);
        let nodes = nodes.map(Vec::as_slice).unwrap_or_default();
        // The runtime counts Subs by place: the fixture must count them the same way.
        let subs = nodes.iter().map(|n| n.get("sub").and_then(whole));
        if !subs.eq((0..nodes.len() as u64).map(Some)) {
            return Err(error("invalid Sub allocation"));
        }
        let mut group = vec![];
        for (sub, node) in nodes.iter().enumerate() {
            if draws(node).is_none() {
                return Err(unsupported("a fraction of a draw"));
            }
            let parent_sub = match arg(node, "parent") {
                None => prediction::NONE,
                // Out of range, it is a parent no node has: the runtime refuses it.
                Some(parent) => {
                    let parent = whole(parent);
                    let parent = parent.ok_or_else(|| unsupported("a parent that isn't whole"))?;
                    let parent = u16::try_from(parent).ok();
                    parent
                        .filter(|p| *p != prediction::NONE)
                        .unwrap_or(prediction::NONE - 1)
                }
            };
            let label = format!("{base}:{sub}");
            let key = node_key(&label, node, fails(args, sub));
            let ability = self.names.abilities.iter().find(|(k, _)| *k == key);
            let ability = ability.expect("every node has an ability").1;
            let gc = view(&self.world, self.gc).expect("the GC exists");
            let grant = gc.grants().iter().find(|g| g.ability == ability);
            let grant = grant.expect("the controller has every ability").handle;
            group.push(Node {
                grant,
                target: arg(node, "target").map(|_| self.other),
                parent_sub,
            });
        }
        let predictable = arg(args, "predictable").and_then(Value::as_bool) != Some(false);
        let seed = seed(args).filter(|_| predictable);
        let submissions =
            prediction::predict_group(&mut self.world, self.gc, &group, seed).map_err(error)?;
        assert_eq!(submissions[0].request.key.base, base);
        self.last_base = base;
        self.sent.insert(base, payload);
        self.sent_in.insert(base, self.frames.len() - 1);
        let mut predicted = false;
        let mut unwound = false;
        let mut applied = vec![];
        for submission in &submissions {
            match submission.predicted {
                Ok(()) => {
                    predicted = true;
                    applied.push(submission.request.key.sub);
                }
                // It was predicted, and then unwound (README, `unwind:B`).
                Err(Declined::Unpredictable) => unwound = true,
                Err(Declined::Ineligible(_) | Declined::ParentIneligible) => {
                    let sub = submission.request.key.sub;
                    self.trace.push(format!("ineligible:{base}:{sub}"));
                }
                Err(
                    Declined::NotReady
                    | Declined::NoSeed
                    | Declined::ActionBound
                    | Declined::Unsupported,
                ) => {}
            }
        }
        let ineligible = |s: &Submission| {
            matches!(
                s.predicted,
                Err(Declined::Ineligible(_) | Declined::ParentIneligible)
            )
        };
        // The README keeps this true: the failure is that of the last node, which ran.
        if flag(args, "local_failure") && submissions.iter().any(ineligible) {
            return Err(unsupported("`local_failure` with an ineligible node"));
        }
        self.applied.insert(base, applied);
        if predicted || unwound {
            self.trace.push(format!("predict:{base}"));
            if unwound {
                self.trace.push(format!("unwind:{base}"));
            }
        } else if !submissions.iter().all(ineligible) {
            self.trace.push(format!("authority:{base}"));
        }
        self.trace.push(format!("send:{base}"));
        Ok(())
    }

    /// The server has the request. It resolves nothing, but the client must know the Base.
    fn receipt(&self, args: &Value) -> Result<(), Failure> {
        let base = arg(args, "base").and_then(whole);
        let base = base.and_then(|b| u32::try_from(b).ok());
        let request = base.and_then(|b| prediction::request(&self.world, self.gc, b));
        request.map(|_| ()).ok_or_else(|| error("unknown request"))
    }

    fn cancel(&mut self, args: &Value) -> Result<(), Failure> {
        let base = arg(args, "base").and_then(whole);
        let base = base.and_then(|b| u32::try_from(b).ok());
        if let Some(base) = base
            && prediction::cancel(&mut self.world, self.gc, base)
        {
            self.trace.push(format!("cancel:{base}"));
        }
        Ok(())
    }

    fn reconnect(&mut self, args: &Value) -> Result<(), Failure> {
        let epoch = arg(args, "epoch").and_then(whole);
        let epoch = epoch.ok_or_else(|| unsupported("an epoch that isn't whole"))?;
        prediction::reconnect(&mut self.world, self.gc, epoch).map_err(error)?;
        if let Some(owner) = arg(args, "owner").and_then(Value::as_str) {
            owner.clone_into(&mut self.owner);
        }
        self.epoch = epoch;
        self.last_base = 0;
        self.sent.clear();
        self.sent_in.clear();
        self.applied.clear();
        self.listed.clear();
        self.trace.push("reconnect".into());
        Ok(())
    }

    fn advance(&mut self, args: &Value) -> Result<(), Failure> {
        let millis = arg(args, "milliseconds")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        if millis < 0.0 {
            return Err(error("time cannot move backwards"));
        }
        let local = micros(millis)?;
        let frames = arg(args, "frames").map_or(Some(1), whole);
        let frames = frames.ok_or_else(|| unsupported("a fraction of a frame"))?;
        // Absent, it is the clock's time, but a clock that moves alone simulates nothing.
        let simulated = match arg(args, "simulation_ms") {
            None => local * frames.min(1),
            Some(ms) => micros(
                ms.as_f64()
                    .ok_or_else(|| unsupported("a simulation time"))?,
            )?,
        };
        let (start, from) = (self.micros, self.simulated);
        if frames == 0 {
            if simulated != 0 {
                return Err(error("simulation time requires frame progress"));
            }
            if prediction::elapse(&mut self.world, self.gc, start + local) {
                self.trace.push("expired".into());
            }
        }
        // Step i ends at the whole ms below total × i / frames, and the last one at the total.
        let split = |total: u64, i: u64| {
            if i == frames {
                total
            } else {
                total * i / (frames * 1000) * 1000
            }
        };
        for i in 1..=frames {
            if prediction::step(&mut self.world, self.gc, start + split(local, i)) {
                self.trace.push("expired".into());
            }
            let end = from + split(simulated, i);
            kepler_ugas::advance(&mut self.world, time(end)).map_err(error)?;
            settle(&mut self.world)?;
            self.frames.push(end);
        }
        self.micros = start + local;
        self.simulated = from + simulated;
        Ok(())
    }

    /// The authority's State: the GC with what the update lists, at the checkpoint, `at`
    /// microseconds. Its `Tick` began as long before as its count and elapsed time say, and has the
    /// stream that the update gives it, or none if the update leaves it out.
    fn state(&self, state: &Value, at: u64) -> Result<prediction::State, Failure> {
        let (mut world, gc, _) = self.names.world();
        if let Some(period) = state.get("period") {
            let millis = self.names.period.ok_or_else(|| unsupported("a period"))?;
            let count = whole(&period["count"]).ok_or_else(|| unsupported("a count"))?;
            let elapsed = period["elapsed"].as_f64();
            let elapsed = elapsed.ok_or_else(|| unsupported("an elapsed time"))?;
            let began = at as f64 / 1000.0 - (count as f64 * millis + elapsed);
            let began = Time::from_seconds(began / 1000.0);
            let began = began.ok_or_else(|| unsupported("a Tick from before time 0"))?;
            kepler_ugas::advance(&mut world, began).map_err(error)?;
            let tick = EffectSpec::new(EffectId::of(TICK));
            let applied = kepler_ugas::apply(&mut world, gc, tick);
            applied.map_err(|e| unsupported(format!("{e:?}")))?;
        }
        kepler_ugas::advance(&mut world, time(at)).map_err(error)?;
        settle(&mut world)?;
        // A tag of a node that this epoch sent is its activation, which the authority still runs:
        // first, as no cooldown of the State may block it, and without what it paid or its cooldown.
        // It paid long ago: Fuel it has now needn't cover the cost again. The update sets Fuel after.
        if state[RESOURCE].is_number() {
            let credit = kepler_ugas::apply(&mut world, gc, EffectSpec::new(EffectId::of(CREDIT)));
            credit.map_err(|e| unsupported(format!("{e:?}")))?;
        }
        let mut tags = vec![];
        for name in state["tags"].as_array().into_iter().flatten() {
            match name.as_str().and_then(|name| self.ability_of(name)) {
                Some(ability) => {
                    let started = kepler_ugas::activate_by_name(&mut world, gc, ability, None);
                    started.map_err(|e| unsupported(format!("{e:?}")))?;
                    let n = self.names.number(name.as_str().unwrap_or_default());
                    let cooldown =
                        EffectId::of(&effect_name(Kind::Cooldown, n.unwrap_or_default()));
                    let paid: Vec<_> = view(&world, gc)
                        .expect("the GC exists")
                        .effects()
                        .filter(|e| e.effect == cooldown)
                        .map(|e| e.handle)
                        .collect();
                    for handle in paid {
                        kepler_ugas::remove(&mut world, gc, handle).map_err(error)?;
                    }
                }
                None => tags.push(name.clone()),
            }
        }
        let mut apply = |effect: EffectId| {
            let applied = kepler_ugas::apply(&mut world, gc, EffectSpec::new(effect));
            applied
                .map(|_| ())
                .map_err(|e| unsupported(format!("{e:?}")))
        };
        if let Some(fuel) = state[RESOURCE].as_f64() {
            let set = self.names.fuel.iter().find(|(v, _)| *v == fuel);
            apply(set.expect("every Fuel has an effect").1)?;
        }
        let tags = Value::Array(tags);
        for (list, field, kind) in [
            (&state["cooldowns"], "cooldowns", Kind::Cooldown),
            (&tags, "tags", Kind::Owned),
            (&state["effects"], "effects", Kind::Server),
        ] {
            for name in list.as_array().into_iter().flatten() {
                let n = name.as_str().and_then(|name| self.names.number(name));
                let n = n.ok_or_else(|| unsupported(format!("the {field} entry {name}")))?;
                apply(EffectId::of(&effect_name(kind, n)))?;
            }
        }
        let captured = prediction::capture(&world, gc).expect("the GC exists");
        if !self.names.tick_draws {
            return Ok(captured);
        }
        // The serialized State is the one way to give an effect a stream, or none.
        let stream = match state["period"].get("stream") {
            Some(stream) => serde_json::to_value(stream_of_json(stream)?).expect("a stream"),
            None => Value::Null,
        };
        let mut captured = serde_json::to_value(captured).expect("a State serializes");
        let tick = tick_in(&captured).ok_or_else(|| unsupported("a State without its Tick"))?;
        captured["controller"]["running"][tick]["stream"] = stream;
        serde_json::from_value(captured).map_err(|e| unsupported(format!("a State: {e}")))
    }

    /// The ability of the node of this epoch that has this `Base:Sub` label, if one was sent.
    fn ability_of(&self, label: &str) -> Option<AbilityId> {
        let (base, sub) = label.split_once(':')?;
        let payload = self.sent.get(&base.parse().ok()?)?;
        let sub = sub.parse::<usize>().ok()?;
        let node = payload["nodes"].as_array()?.get(sub)?;
        let key = node_key(label, node, fails(payload, sub));
        let ability = self.names.abilities.iter().find(|(k, _)| *k == key);
        ability.map(|(_, ability)| *ability)
    }

    fn update(&mut self, args: &Value) -> Result<(), Failure> {
        let epoch = arg(args, "epoch").map_or(Some(self.epoch), whole);
        let owner = arg(args, "owner").map_or(Some(&self.owner[..]), Value::as_str);
        // Addressed to another client: the transport drops it.
        if epoch != Some(self.epoch) || owner != Some(&self.owner[..]) {
            return Ok(());
        }
        let checkpoint = arg(args, "checkpoint_frame").map_or(Some(0), whole);
        let checkpoint =
            checkpoint.ok_or_else(|| unsupported("a checkpoint that isn't a frame"))?;
        // A frame the client hasn't run has no time: the client refuses the update for its frame.
        let at = usize::try_from(checkpoint).ok();
        let at = at.and_then(|f| self.frames.get(f).copied());
        let at = at.unwrap_or(self.simulated);
        let number = |value: &Value| whole(value).and_then(|n| u32::try_from(n).ok());
        let numbers = |value: Option<&Value>| -> Result<Vec<u32>, Failure> {
            let values = value.and_then(Value::as_array).into_iter().flatten();
            let numbers = values.map(|v| number(v).ok_or_else(|| unsupported("a Base")));
            numbers.collect()
        };
        let mut outcomes = vec![];
        for group in arg(args, "outcomes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let base = number(&group["base"]).ok_or_else(|| unsupported("a Base"))?;
            let accepted = group["accepted"].as_array().into_iter().flatten();
            let accepted = accepted.map(|a| a.as_bool().ok_or_else(|| unsupported("an outcome")));
            let accepted = accepted.collect::<Result<_, _>>()?;
            outcomes.push(GroupOutcome { base, accepted });
        }
        let revision = arg(args, "revision").and_then(whole);
        let update = Update {
            epoch: self.epoch,
            revision: revision.ok_or_else(|| unsupported("a revision"))?,
            resolved_through: arg(args, "resolved_through")
                .map_or(Some(0), number)
                .unwrap_or(0),
            outcomes,
            included: numbers(arg(args, "included"))?,
            state: self.state(&args["state"], at)?,
            checkpoint,
            complete_history: arg(args, "complete_history").and_then(Value::as_bool) != Some(false),
        };
        let journal = prediction::status(&self.world, self.gc)
            .expect("the GC predicts")
            .journal;
        let reconciled = prediction::update(&mut self.world, self.gc, &update);
        if let Ok(Reconciled::Applied { .. } | Reconciled::Resynchronized) = reconciled {
            let tags = args["state"]["tags"].as_array().into_iter().flatten();
            self.listed = tags.filter_map(Value::as_str).map(str::to_owned).collect();
        }
        if reconciled.is_ok() {
            settle(&mut self.world)?;
        }
        match reconciled {
            Ok(Reconciled::Ignored) => Ok(()),
            Ok(Reconciled::Resynchronized) => {
                self.trace.push("resync".into());
                Ok(())
            }
            Ok(Reconciled::Applied {
                replayed,
                dropped,
                steps,
            }) => {
                // By frame: a step comes before the requests of its frame.
                let mut events: Vec<(usize, bool, String)> = vec![];
                for frame in steps {
                    let frame = usize::try_from(frame).expect("a frame that ran");
                    events.push((frame, false, format!("replay-step:{frame}")));
                }
                for base in journal {
                    let frame = self.sent_in[&base];
                    let gone = dropped.iter().filter(|(b, _)| *b == base);
                    for (_, sub) in gone {
                        if let Some(applied) = self.applied.get_mut(&base) {
                            applied.retain(|s| s != sub);
                        }
                        events.push((frame, true, format!("ineligible:{base}:{sub}")));
                    }
                    if replayed.contains(&base) {
                        events.push((frame, true, format!("replay:{base}")));
                    }
                }
                // Stable: the requests of a frame keep the journal's order.
                events.sort_by_key(|(frame, request, _)| (*frame, *request));
                self.trace
                    .extend(events.into_iter().map(|(.., entry)| entry));
                self.trace.push(format!("update:{}", update.revision));
                Ok(())
            }
            Err(why) => {
                self.trace.push("resync".into());
                Err(error(why))
            }
        }
    }

    /// The raw words that each node of the speculation drew, from the stream that the runtime keys
    /// by its Seed and Sub, and started again at each application.
    fn rolls(&self) -> Value {
        let status = prediction::status(&self.world, self.gc).expect("the GC predicts");
        let mut rolls = Map::new();
        for base in status.journal {
            let group = prediction::group(&self.world, self.gc, base).expect("a journal's request");
            for &sub in &self.applied[&base] {
                let node = &self.sent[&base]["nodes"][usize::from(sub)];
                let n = draws(node).expect("checked at submit");
                let key = group[usize::from(sub)].key;
                if n == 0 {
                    continue;
                }
                let seed = key.seed.expect("a predicted request has a seed");
                let mut stream = Pcg32::new(seed, key.sub);
                let words: Vec<u32> = (0..n).map(|_| stream.next_u32()).collect();
                rolls.insert(format!("{base}:{sub}"), json!(words));
            }
        }
        Value::Object(rolls)
    }

    /// The observation after a step.
    pub fn observe(&self) -> Value {
        // Before the view, which holds the world's controllers.
        let stream = tick_stream(&self.world, self.gc);
        let view = view(&self.world, self.gc).expect("the GC exists");
        let mut lists: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for effect in view.effects() {
            if let Some((kind, label)) = self.names.kind_of(effect.effect) {
                let field = match kind {
                    Kind::Cooldown => "cooldowns",
                    Kind::Owned => "tags",
                    Kind::Server => "effects",
                };
                lists.entry(field).or_default().push(label);
            }
        }
        // The State's tags first, in the order of the update, whether an effect or an activation
        // holds them. Then those of the speculation's activations.
        let mut speculative = vec![];
        for grant in view.active() {
            let ability = view.grants().iter().find(|g| g.handle == grant);
            let ability = ability.expect("a running grant").ability;
            let key = self.names.abilities.iter().find(|(_, a)| *a == ability);
            let label = key.and_then(|(k, _)| k.split('|').next());
            let label = label.expect("a node's ability");
            if self.listed.iter().any(|l| l == label) {
                lists.entry("tags").or_default().push(label);
            } else {
                speculative.push(label);
            }
        }
        let tags = lists.entry("tags").or_default();
        tags.sort_by_key(|tag| self.listed.iter().position(|l| l == tag));
        tags.extend(speculative);
        let mut state = Map::new();
        let fuel = view.current(AttributeId::of("Fuel"));
        state.insert(RESOURCE.into(), json!(fuel));
        for field in ["cooldowns", "tags", "effects"] {
            let list = lists.remove(field).unwrap_or_default();
            state.insert(field.into(), json!(list));
        }
        if let Some(millis) = self.names.period {
            let tick = view.effects().find(|e| e.effect == EffectId::of(TICK));
            let tick = tick.expect("the GC keeps its Tick");
            let now = time(self.simulated).seconds();
            let ran = now - tick.start.seconds() + tick.age.seconds();
            let elapsed = ran * 1000.0 - tick.executions as f64 * millis;
            let mut period = json!({"elapsed": elapsed, "count": tick.executions});
            if let Some(stream) = stream {
                period["stream"] = stream_json(&stream);
            }
            state.insert("period".into(), period);
        }
        let status = prediction::status(&self.world, self.gc).expect("the GC predicts");
        json!({
            "state": state,
            "overlays": prediction::overlays(&self.world, self.gc)
                .expect("the GC predicts")
                .iter()
                .map(|o| format!("{}:{}", o.base, o.sub))
                .collect::<Vec<_>>(),
            "pending": status.pending,
            "journal": status.journal,
            "history_frames": status.records,
            "ready": status.ready,
            "revision": status.revision,
            "watermark": status.watermark,
            "epoch": status.epoch,
            "trace": self.trace,
            "rolls": self.rolls(),
        })
    }
}
