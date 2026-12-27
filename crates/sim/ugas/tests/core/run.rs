//! Plays a scenario and writes down what the README of the corpus calls observations.

use crate::scenario::{CONTROLLER, Call, DocumentCall, Entry, Scenario};
use kepler_ecs::{Entity, Schedule, World};
use kepler_ugas::content::Content;
use kepler_ugas::save::{self, Digits, Reason, Record, Refused, Snapshot};
use kepler_ugas::{
    AbilityId, AttributeId, ControllerId, CueKind, EffectId, EffectSpec, Event, EventKind, Events,
    GrantHandle, Handle, InputId, Outcome, Rejected, TagId, Time,
};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::Arc;

/// How time passes. The result must not depend on it (UGAS §9.3 rule 4).
#[derive(Clone, Copy, Debug)]
pub enum Pace {
    /// By 60 Hz ticks, as in a game. The last one stops early if a call comes before its end.
    Ticks,
    /// From one call to the next at once.
    Jumps,
    /// By steps of this many seconds.
    Steps(f64),
}

/// What to do after a step, although it must not make a difference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reload {
    Never,
    /// Go on in a new world, loaded from a save of the old one. After every tick and call.
    World,
    /// Load the entity from its own save document. After every instant: a document closes it.
    Document,
}

/// The entity at the end of an instant.
pub struct Moment {
    pub at: Time,
    pub document: Snapshot,
    /// Whether an entry of the timeline did something at this instant.
    pub has_calls: bool,
}

pub struct Run {
    pub content: Arc<Content>,
    pub moments: Vec<Moment>,
    /// When which effect executed.
    pub executions: Vec<(Time, String)>,
    /// One for each expectation.
    pub observed: Vec<Value>,
    /// The state after each step of the scenario.
    pub hashes: Vec<u64>,
}

struct Player {
    content: Arc<Content>,
    world: World,
    schedule: Schedule,
    entity: Entity,
    now: Time,
    pace: Pace,
    reload: Reload,
    hashes: Vec<u64>,
    /// With a rejection for each call that failed: the runtime has no event for it.
    events: Vec<(Time, String, &'static str)>,
    cues: Vec<(Time, String, &'static str, String)>,
    /// The entry that made an instance.
    makers: BTreeMap<Handle, Option<String>>,
    /// By the name that the scenario gives them.
    documents: BTreeMap<String, Snapshot>,
    /// What came of the loads, by id, and of the advances, by the name of the result.
    loads: BTreeMap<String, Value>,
    advances: BTreeMap<String, Value>,
    /// Every text of the scenario: the runtime knows abilities and inputs only by their ids.
    texts: Vec<String>,
}

fn texts(json: &Value, found: &mut Vec<String>) {
    match json {
        Value::String(text) => found.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| texts(item, found)),
        Value::Object(fields) => fields.values().for_each(|field| texts(field, found)),
        _ => {}
    }
}

fn new_world(content: &Arc<Content>) -> World {
    let mut world = World::new();
    kepler_ugas::install(&mut world, content.clone());
    world
}

fn time(seconds: f64) -> Result<Time, String> {
    Time::from_seconds(seconds).ok_or_else(|| format!("{seconds} is no time"))
}

impl Player {
    fn new(content: Content, seed: u64, pace: Pace, reload: Reload) -> Result<Self, String> {
        let content = Arc::new(content);
        let mut world = new_world(&content);
        let entity = world.spawn();
        kepler_ugas::add_controller(&mut world, entity, ControllerId::of(CONTROLLER), seed)
            .map_err(|e| e.to_string())?;
        let mut schedule = Schedule::new();
        schedule.add("ugas", kepler_ugas::tick);
        Ok(Self {
            content,
            world,
            schedule,
            entity,
            now: Time::ZERO,
            pace,
            reload,
            hashes: vec![],
            events: vec![],
            cues: vec![],
            makers: BTreeMap::new(),
            documents: BTreeMap::new(),
            loads: BTreeMap::new(),
            advances: BTreeMap::new(),
            texts: vec![],
        })
    }

    /// Ends a step: writes down the events and the hash.
    fn step(&mut self) -> Result<(), String> {
        let events = self.world.resource_mut::<Events>().take();
        for event in events {
            self.log(&event);
        }
        self.hashes
            .push(self.world.hash().map_err(|e| e.to_string())?);
        if self.reload == Reload::World {
            let save = self.world.save().map_err(|e| e.to_string())?;
            self.world = new_world(&self.content);
            self.world.load(&save).map_err(|e| e.to_string())?;
            kepler_ugas::check(&self.world).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn log(&mut self, event: &Event) {
        let effect = self.content.effect(event.effect).unwrap();
        let name = match event.kind {
            EventKind::Applied => "applied",
            EventKind::Executed => "executed",
            EventKind::Expired => "expired",
            EventKind::Removed => "removed",
            EventKind::Merged => "merged",
            EventKind::Queued => "queued",
            EventKind::Refreshed => "refreshed",
            EventKind::Rejected(_) => "rejected",
            EventKind::Cue { kind, tag } => {
                let kind = match kind {
                    CueKind::Execute => "Execute",
                    CueKind::Add => "Add",
                    CueKind::Remove => "Remove",
                };
                let cue = self.cue_name(event.effect, tag);
                self.cues.push((event.at, cue, kind, effect.name.clone()));
                return;
            }
        };
        self.events.push((event.at, effect.name.clone(), name));
    }

    fn cue_name(&self, effect: EffectId, tag: TagId) -> String {
        let effect = self.content.effect(effect).unwrap();
        let cue = effect.cues.iter().find(|c| c.id() == tag).unwrap();
        cue.name().to_owned()
    }

    fn go_to(&mut self, to: Time) -> Result<(), String> {
        match self.pace {
            Pace::Ticks => loop {
                let end = Time::from_ticks(self.world.tick() + 1);
                if end > to {
                    break;
                }
                self.schedule
                    .tick(&mut self.world)
                    .map_err(|e| e.to_string())?;
                self.step()?;
            },
            Pace::Jumps => {}
            Pace::Steps(seconds) => {
                let first = (0..)
                    .map(|n| f64::from(n) * seconds)
                    .take_while(|s| *s < to.seconds());
                for at in first {
                    kepler_ugas::advance(&mut self.world, time(at)?).map_err(|e| e.to_string())?;
                }
            }
        }
        kepler_ugas::advance(&mut self.world, to).map_err(|e| e.to_string())?;
        self.now = to;
        self.step()
    }

    /// The outcome, and the instance that the application refers to.
    fn apply(
        &mut self,
        name: &str,
        level: NonZeroU32,
        id: Option<&String>,
    ) -> Result<(&'static str, Option<Handle>), String> {
        let effect = EffectId::of(name);
        let result = kepler_ugas::apply(&mut self.world, self.entity, EffectSpec { effect, level });
        let application = match result {
            Ok(application) => application,
            Err(Rejected::UnknownEffect) => return Err(format!("no effect `{name}`")),
            Err(e @ Rejected::Overflow(_)) => return Err(e.to_string()),
            Err(_) => {
                let now = self.now;
                self.events.push((now, name.to_owned(), "rejected"));
                return Ok(("rejected", None));
            }
        };
        let handle = application.handle;
        let outcome = match application.outcome {
            Outcome::Applied => "applied",
            Outcome::Merged => "merged",
            Outcome::Queued => "queued",
            Outcome::Refreshed => "refreshed",
        };
        // A merge and a refresh refer to an instance that an earlier entry made.
        if matches!(application.outcome, Outcome::Applied | Outcome::Queued) {
            self.makers.insert(handle, id.cloned());
        }
        Ok((outcome, Some(handle)))
    }

    /// The document of the entity, written and read as JSON.
    fn capture(&mut self) -> Result<Snapshot, String> {
        let document = save::capture(&mut self.world, self.entity, CONTROLLER);
        let document = document.map_err(|e| e.to_string())?;
        let json = portable(&document)?.to_string();
        let read = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        // This checks it and does nothing else.
        save::advance(&self.content, &read, 0.0, None).map_err(|e| e.to_string())?;
        if document == read {
            Ok(read)
        } else {
            Err("a document changed on its way through JSON".into())
        }
    }

    fn restore(&mut self, document: &Snapshot) -> Result<(), Refused> {
        save::restore(&mut self.world, self.entity, CONTROLLER, document)
    }

    /// Loads or advances a document, and must leave everything as it is if that is refused.
    fn document_call(&mut self, call: &DocumentCall, id: Option<&String>) -> Result<(), String> {
        let missing = |name: &str| format!("no document `{name}`");
        match *call {
            DocumentCall::Save(name) => {
                let document = self.capture()?;
                self.documents.insert(name.into(), document);
            }
            DocumentCall::Restore(name) => {
                let document = self.documents.get(name).cloned();
                let document = document.ok_or_else(|| missing(name))?;
                self.restore(&document).map_err(|e| e.to_string())?;
            }
            DocumentCall::Load(json) => {
                let before = self.world.save().map_err(|e| e.to_string())?;
                let loaded = read(json).and_then(|document| self.restore(&document));
                match &loaded {
                    // Its handles are its own.
                    Ok(()) => self.makers.clear(),
                    Err(_) if self.world.save().is_ok_and(|after| after == before) => {}
                    Err(_) => return Err("a refused load changed the world".into()),
                }
                let id = id.ok_or("a load without an id")?.clone();
                self.loads.insert(id, outcome("loaded", &loaded));
            }
            DocumentCall::Advance {
                from,
                by,
                to,
                timestamp,
            } => {
                let source = match from.as_str() {
                    Some(name) => Ok(self
                        .documents
                        .get(name)
                        .ok_or_else(|| missing(name))?
                        .clone()),
                    None => read(from),
                };
                let advanced = source.and_then(|source| {
                    let advanced = save::advance(&self.content, &source, by, timestamp)?;
                    Ok((source, advanced))
                });
                let mut seen = outcome("advanced", &advanced);
                if let Ok((source, advanced)) = advanced {
                    let maker = |record: &Record| {
                        let mut makers = self.makers.iter();
                        let found = makers.find(|(h, _)| Digits::from(**h) == record.handle);
                        found.filter(|_| from.is_string()).map(|(_, id)| id)
                    };
                    let executions = advanced.executions.iter().map(|e| {
                        json!({
                            "effect": e.record.effect_class,
                            "apply": maker(&e.record),
                            "first_at": e.first_at,
                            "period": e.period,
                            "count": e.count,
                            "on_application": e.on_application,
                        })
                    });
                    let expirations = advanced.expirations.iter().map(|e| {
                        json!({
                            "effect": e.record.effect_class,
                            "apply": maker(&e.record),
                            "at": e.at,
                            "effects": e.effects,
                        })
                    });
                    seen["list"] = executions.collect();
                    seen["expirations"] = expirations.collect();
                    seen["issues_grant_handles"] =
                        json!(last_grant(&advanced.document) > last_grant(&source));
                    self.documents.insert(to.into(), advanced.document);
                }
                self.advances.insert(to.into(), seen);
            }
        }
        Ok(())
    }

    /// What a check of one moment sees now.
    fn look(&self, expect: &Value) -> Result<Value, String> {
        let view = kepler_ugas::view(&self.world, self.entity).ok_or("the controller is gone")?;
        if expect["check"] == "active_cues" {
            let cues = view.active_cues().into_iter().map(|c| {
                json!({
                    "cue": self.cue_name(c.effect, c.tag),
                    "effect": self.content.effect(c.effect).unwrap().name,
                    "level": c.level,
                })
            });
            return Ok(json!({ "cues": cues.collect::<Vec<_>>() }));
        }
        if expect["check"] == "affordable" {
            let mut cost = EffectSpec::new(EffectId::of(expect["cost"].as_str().ok_or("no cost")?));
            if let Some(level) = expect.get("level") {
                cost.level = serde_json::from_value(level.clone()).map_err(|e| e.to_string())?;
            }
            return Ok(json!({ "affordable": view.affordable(cost) }));
        }
        if expect["check"] == "grants" {
            let grants = view.grants().iter().map(|grant| {
                let ability = self
                    .texts
                    .iter()
                    .find(|t| AbilityId::of(t) == grant.ability);
                let mut seen = json!({"ability": ability, "level": grant.level});
                if let Some(input) = grant.input {
                    seen["input"] = json!(self.texts.iter().find(|t| InputId::of(t) == input));
                }
                if let Some(source) = grant.source {
                    seen["held_by"] = json!(self.makers.get(&source));
                }
                seen
            });
            return Ok(json!({ "grants": grants.collect::<Vec<_>>() }));
        }
        let mut seen = Map::new();
        for (key, asserted) in expect.as_object().unwrap() {
            // The counts of `has_tags` go to `all_tags`, as the README says.
            let (kind, names): (_, Vec<&str>) = match (key.as_str(), asserted) {
                ("current" | "base" | "tags" | "all_tags", Value::Object(wanted)) => {
                    (key.as_str(), wanted.keys().map(String::as_str).collect())
                }
                ("has_tags", Value::Array(wanted)) => (
                    "all_tags",
                    wanted.iter().filter_map(Value::as_str).collect(),
                ),
                _ => continue,
            };
            let values = seen.entry(kind).or_insert_with(|| json!({}));
            for name in names {
                let attribute = AttributeId::of(name);
                values[name] = match kind {
                    "current" => json!(view.current(attribute)),
                    "base" => json!(view.base(attribute)),
                    "tags" => json!(view.tag_count(TagId::of(name))),
                    _ => json!(view.all_tag_count(TagId::of(name))),
                };
            }
        }
        Ok(Value::Object(seen))
    }

    /// What a check of the whole run sees at the end.
    fn recall(&self, expect: &Value, outcomes: &BTreeMap<&str, &str>) -> Result<Value, String> {
        let text = |key: &str| {
            expect[key]
                .as_str()
                .ok_or_else(|| format!("a check without `{key}`"))
        };
        Ok(match text("check")? {
            "application" => {
                let id = text("id")?;
                let outcome = outcomes.get(id).ok_or_else(|| format!("no entry `{id}`"))?;
                json!({ "outcome": outcome })
            }
            "executions" => {
                let effect = text("effect")?;
                let until = expect["until"].as_f64().map(time).transpose()?;
                let count = self
                    .events
                    .iter()
                    .filter(|(at, e, kind)| {
                        e == effect && *kind == "executed" && until.is_none_or(|until| *at <= until)
                    })
                    .count();
                json!({ "count": count })
            }
            "events" => {
                let effect = text("effect")?;
                let events = self.events.iter().filter(|(_, e, _)| e == effect);
                let events = events.map(|(at, _, e)| json!({"event": e, "at": at.seconds()}));
                json!({ "sequence": events.collect::<Vec<_>>() })
            }
            "cues" => {
                let cue = expect.get("cue").map(|_| text("cue")).transpose()?;
                let cues = self
                    .cues
                    .iter()
                    .filter(|(_, c, ..)| cue.is_none_or(|cue| c == cue));
                let cues = cues.map(|(at, cue, kind, effect)| {
                    json!({"at": at.seconds(), "cue": cue, "type": kind, "effect": effect})
                });
                json!({ "sequence": cues.collect::<Vec<_>>() })
            }
            "load" => found(&self.loads, text("id")?)?,
            "advance" | "missed" => found(&self.advances, text("as")?)?,
            "saved" => {
                let name = text("save")?;
                let document = self.documents.get(name);
                let document = document.ok_or_else(|| format!("no document `{name}`"))?;
                json!({ "document": portable(document)? })
            }
            other => return Err(format!("not supported: the check `{other}`")),
        })
    }
}

fn found(seen: &BTreeMap<String, Value>, name: &str) -> Result<Value, String> {
    let seen = seen.get(name).cloned();
    seen.ok_or_else(|| format!("nothing is named `{name}`"))
}

/// A document as other programs want it: without the fields that are absent.
fn portable(document: &Snapshot) -> Result<Value, String> {
    fn clean(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                fields.retain(|_, value| !value.is_null());
                fields.values_mut().for_each(clean);
            }
            Value::Array(items) => items.iter_mut().for_each(clean),
            _ => {}
        }
    }
    let mut json = serde_json::to_value(document).map_err(|e| e.to_string())?;
    clean(&mut json);
    Ok(json)
}

/// JSON that isn't a document is malformed.
fn read(json: &Value) -> Result<Snapshot, Refused> {
    serde_json::from_value(json.clone()).map_err(|e| Refused {
        reason: Reason::Malformed,
        detail: e.to_string(),
    })
}

fn outcome<T>(success: &str, result: &Result<T, Refused>) -> Value {
    let reason = match result {
        Ok(_) => return json!({ "outcome": success }),
        Err(refused) => match refused.reason {
            Reason::UnsupportedVersion => "unsupported-version",
            Reason::Malformed => "malformed",
            Reason::UnknownReference => "unknown-reference",
            Reason::ContentMismatch => "content-mismatch",
            Reason::ValueMismatch => "value-mismatch",
            Reason::NotSupported => "not supported",
            Reason::InvalidTime => return json!({ "outcome": "refused" }),
        },
    };
    json!({ "outcome": "refused", "reason": reason })
}

/// `lastGrantHandle`, or what it is if it's left out.
fn last_grant(document: &Snapshot) -> u64 {
    let held = document
        .active_effects
        .iter()
        .flat_map(|r| &r.grant_handles);
    let free = document.granted_abilities.iter().map(|g| &g.handle);
    let greatest = held.chain(free).max();
    let last = document.last_grant_handle.as_ref().or(greatest);
    last.map_or(0, |handle| handle.0)
}

/// Whether a check looks at one moment.
fn has_moment(expect: &Value) -> bool {
    ["state", "active_cues", "grants", "affordable"]
        .iter()
        .any(|check| expect["check"] == *check)
}

/// What an entry of the timeline made.
#[derive(Clone, Copy)]
enum Made {
    Nothing,
    Instance(Handle),
    Grant(GrantHandle),
}

/// # Errors
/// If the scenario needs something that the runtime or this runner can't do.
pub fn run(json: &str, pace: Pace, reload: Reload) -> Result<Run, String> {
    let scenario = Scenario::read(json)?;
    let (timeline, expect) = (scenario.timeline, scenario.expect);
    let seed = scenario.world.seed()?;
    let mut player = Player::new(scenario.world.content(&timeline)?, seed, pace, reload)?;
    texts(
        &serde_json::from_str(json).map_err(|e| e.to_string())?,
        &mut player.texts,
    );
    let mut observed: Vec<Option<Value>> = vec![None; expect.len()];

    let end = time(scenario.duration)?;
    let mut instants = vec![end];
    for entry in &timeline {
        instants.push(time(entry.at)?);
        instants.extend(entry.end().map(time).transpose()?);
    }
    for expect in expect.iter().filter(|e| has_moment(e)) {
        instants.extend(expect["at"].as_f64().map(time).transpose()?);
    }
    instants.sort();
    instants.dedup();
    if instants.last() != Some(&end) {
        return Err("something happens after the end".into());
    }

    // For the checks of the moment right before or after an entry.
    let look = |player: &Player, observed: &mut Vec<Option<Value>>, entry: &Entry, when: &str| {
        for (expect, seen) in expect.iter().zip(observed) {
            if has_moment(expect) && entry.id.is_some() && expect[when] == json!(entry.id) {
                *seen = Some(player.look(expect)?);
            }
        }
        Ok::<_, String>(())
    };
    let mut made = vec![Made::Nothing; timeline.len()];
    let mut outcomes = BTreeMap::new();
    let mut moments = vec![];
    for now in instants {
        player.go_to(now)?;
        for (position, entry) in timeline.iter().enumerate() {
            if time(entry.at)? != now {
                continue;
            }
            let call = entry.call()?;
            if matches!(call, Call::Document(_)) {
                continue;
            }
            look(&player, &mut observed, entry, "before")?;
            made[position] = match call {
                Call::Document(_) => Made::Nothing,
                Call::Apply(name, level) => {
                    let (outcome, handle) = player.apply(name, level, entry.id.as_ref())?;
                    if let Some(id) = &entry.id {
                        outcomes.insert(id.as_str(), outcome);
                    }
                    handle.map_or(Made::Nothing, Made::Instance)
                }
                Call::Grant(ability) => {
                    let grant = kepler_ugas::grant(&mut player.world, player.entity, ability);
                    Made::Grant(grant.ok_or("the controller is gone")?)
                }
            };
            player.step()?;
            look(&player, &mut observed, entry, "after")?;
        }
        for (entry, made) in timeline.iter().zip(&made) {
            if entry.end().map(time).transpose()? != Some(now) {
                continue;
            }
            let (world, entity) = (&mut player.world, player.entity);
            match *made {
                Made::Nothing => {}
                Made::Instance(handle) => {
                    kepler_ugas::remove(world, entity, handle).map_err(|e| e.to_string())?;
                }
                Made::Grant(handle) => {
                    kepler_ugas::ungrant(world, entity, handle);
                }
            }
            player.step()?;
        }
        kepler_ugas::settle(&mut player.world).map_err(|e| e.to_string())?;
        player.step()?;
        for entry in &timeline {
            let Call::Document(call) = entry.call()? else {
                continue;
            };
            if time(entry.at)? != now {
                continue;
            }
            look(&player, &mut observed, entry, "before")?;
            player.document_call(&call, entry.id.as_ref())?;
            player.step()?;
            look(&player, &mut observed, entry, "after")?;
        }
        let calls = timeline.iter().flat_map(|e| [Some(e.at), e.end()]);
        let mut calls = calls.flatten().map(time);
        let has_calls = calls.any(|at| at == Ok(now));
        let document = player.capture()?;
        if reload == Reload::Document {
            player.restore(&document).map_err(|e| e.to_string())?;
        }
        moments.push(Moment {
            at: now,
            document,
            has_calls,
        });
        for (expect, seen) in expect.iter().zip(&mut observed) {
            let at = expect["at"].as_f64().map(time).transpose()?;
            if has_moment(expect) && at == Some(now) {
                *seen = Some(player.look(expect)?);
            }
        }
    }

    let observed = expect
        .iter()
        .zip(observed)
        .map(|(expect, seen)| match seen {
            Some(seen) => Ok(seen),
            None if has_moment(expect) => Err(format!("a check of an unknown moment: {expect}")),
            None => player.recall(expect, &outcomes),
        })
        .collect::<Result<_, _>>()?;
    let executed = player.events.into_iter().filter(|e| e.2 == "executed");
    Ok(Run {
        content: player.content,
        moments,
        executions: executed.map(|(at, effect, _)| (at, effect)).collect(),
        observed,
        hashes: player.hashes,
    })
}
