//! Plays a scenario and writes down what the README of the corpus calls observations.

use crate::scenario::{CONTROLLER, Scenario};
use kepler_ecs::{Entity, Schedule, World};
use kepler_ugas::content::Content;
use kepler_ugas::{
    AttributeId, ControllerId, CueKind, EffectId, EffectSpec, Event, EventKind, Events, Handle,
    Outcome, TagId, Time,
};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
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

pub struct Run {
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
    pace: Pace,
    /// Whether to go on in a new world, loaded from a save, after every step.
    reload: bool,
    hashes: Vec<u64>,
    /// With a rejection for each application that failed: the runtime has no event for it.
    events: Vec<(Time, String, &'static str)>,
    cues: Vec<(Time, String, &'static str, String)>,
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
    fn new(content: Content, pace: Pace, reload: bool) -> Result<Self, String> {
        let content = Arc::new(content);
        let mut world = new_world(&content);
        let entity = world.spawn();
        kepler_ugas::add_controller(&mut world, entity, ControllerId::of(CONTROLLER))
            .map_err(|e| e.to_string())?;
        let mut schedule = Schedule::new();
        schedule.add("ugas", kepler_ugas::tick);
        Ok(Self {
            content,
            world,
            schedule,
            entity,
            pace,
            reload,
            hashes: vec![],
            events: vec![],
            cues: vec![],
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
        if self.reload {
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
        self.step()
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
            other => return Err(format!("not supported: the check `{other}`")),
        })
    }
}

/// Whether a check looks at one moment.
fn has_moment(expect: &Value) -> bool {
    expect["check"] == "state" || expect["check"] == "active_cues"
}

/// # Errors
/// If the scenario needs something that the runtime or this runner can't do.
pub fn run(json: &str, pace: Pace, reload: bool) -> Result<Run, String> {
    let scenario = Scenario::read(json)?;
    let (timeline, expect) = (scenario.timeline, scenario.expect);
    let mut player = Player::new(scenario.world.content()?, pace, reload)?;
    let mut observed: Vec<Option<Value>> = vec![None; expect.len()];

    let end = time(scenario.duration)?;
    let mut instants = vec![end];
    for entry in &timeline {
        instants.push(time(entry.at)?);
        instants.extend(entry.remove_at.map(time).transpose()?);
    }
    for expect in expect.iter().filter(|e| has_moment(e)) {
        instants.extend(expect["at"].as_f64().map(time).transpose()?);
    }
    instants.sort();
    instants.dedup();
    if instants.last() != Some(&end) {
        return Err("something happens after the end".into());
    }

    let mut handles: Vec<Option<Handle>> = vec![None; timeline.len()];
    let mut outcomes = BTreeMap::new();
    for now in instants {
        player.go_to(now)?;
        for (position, entry) in timeline.iter().enumerate() {
            if time(entry.at)? != now {
                continue;
            }
            let look = |player: &Player, observed: &mut Vec<Option<Value>>, when: &str| {
                for (expect, seen) in expect.iter().zip(observed) {
                    if has_moment(expect) && entry.id.is_some() && expect[when] == json!(entry.id) {
                        *seen = Some(player.look(expect)?);
                    }
                }
                Ok::<_, String>(())
            };
            look(&player, &mut observed, "before")?;
            let mut spec = EffectSpec::new(EffectId::of(&entry.apply));
            spec.level = entry.level.unwrap_or(spec.level);
            let result = kepler_ugas::apply(&mut player.world, player.entity, spec);
            let outcome = match result.map(|a| a.outcome) {
                Ok(Outcome::Applied) => "applied",
                Ok(Outcome::Merged) => "merged",
                Ok(Outcome::Queued) => "queued",
                Ok(Outcome::Refreshed) => "refreshed",
                Err(kepler_ugas::Rejected::UnknownEffect) => {
                    return Err(format!("no effect `{}`", entry.apply));
                }
                Err(e @ kepler_ugas::Rejected::Overflow(_)) => return Err(e.to_string()),
                Err(_) => {
                    player.events.push((now, entry.apply.clone(), "rejected"));
                    "rejected"
                }
            };
            handles[position] = result.ok().map(|a| a.handle);
            if let Some(id) = &entry.id {
                outcomes.insert(id.as_str(), outcome);
            }
            player.step()?;
            look(&player, &mut observed, "after")?;
        }
        for (entry, handle) in timeline.iter().zip(&handles) {
            let due = entry.remove_at.map(time).transpose()? == Some(now);
            if let (true, Some(handle)) = (due, handle) {
                kepler_ugas::remove(&mut player.world, player.entity, *handle)
                    .map_err(|e| e.to_string())?;
                player.step()?;
            }
        }
        kepler_ugas::settle(&mut player.world).map_err(|e| e.to_string())?;
        player.step()?;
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
    Ok(Run {
        observed,
        hashes: player.hashes,
    })
}
