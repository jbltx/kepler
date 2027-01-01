//! Drives each unit with `mind_driver` by what its player sends: a decision to walk a way, chase one
//! it perceives or stand, which holds for [`HOLDS`] ticks, and a line to say for [`SHOWS`] ticks.
//! A decision takes the unit from the chase block: it writes `chase_targets` while it holds, and
//! gives back what was there when it ends, or what somebody else wrote there since.

use kepler_sdk::prelude::Vec;

use kepler_sdk::math;
use kepler_sdk::{Access, Entity, System, Tick, component};

/// `[player]`: who drives the unit, from 0 in the order the players joined. Only read.
const DRIVER: &str = "mind_driver";
/// `[kind, a, b, left]`: the decision that holds, and for how many more ticks after this one.
/// [`WALK`] has the way in `a` and `b`, [`CHASE`] the target in `a`.
const DECISION: &str = "mind_decision";
/// `[line, left]`: the line that shows, and for how many more ticks.
const SAYS: &str = "mind_says";
/// `[had, entity, …]`: the `chase_targets` that the unit had before the decision took it over,
/// with `had` 0 if it had none.
const KEPT: &str = "mind_kept";
/// The chase block's. The decision writes it while it holds.
const TARGETS: &str = "chase_targets";
/// Ends what a chase decision writes into `chase_targets`, after its target. The chase skips it,
/// as it is no entity, and a perception never writes it: so what the decision wrote is told apart
/// from a perception that sees only that target.
const OURS: f64 = -1.0;
/// The chase block's: `[x, z]`, of length one.
const FACING: &str = "chase_facing";

const DECIDE: &str = "MindDecide";
const WALK_X: &str = "MindWalkX";
const WALK_Z: &str = "MindWalkZ";
const TARGET: &str = "MindTarget";
const SAY: &str = "MindSay";

const SPEED: &str = "MindSpeed";
/// Who has it takes no decision, and nobody chases them.
const DEAD: &str = "State.Dead";

const WALK: f64 = 1.0;
const CHASE: f64 = 2.0;
const STAND: f64 = 3.0;
/// The line that ends the line that shows.
const HUSH: f64 = -1.0;

/// How many ticks a decision holds: two seconds.
const HOLDS: f64 = 120.0;
/// How many ticks a line shows: four seconds.
const SHOWS: f64 = 240.0;

pub struct Mind;

impl System for Mind {
    const READS: &'static [Access] = &[component(DRIVER)];
    const WRITES: &'static [Access] = &[
        component(DECISION),
        component(SAYS),
        component(KEPT),
        component(TARGETS),
        component(FACING),
    ];

    fn run(tick: &mut Tick) {
        // Before a decision changes or ends: what somebody else wrote this tick is kept.
        for unit in tick.entities(DECISION) {
            keep(tick, unit);
        }
        for unit in tick.entities(SAYS) {
            let mut says = tick.get(SAYS, unit).unwrap_or_default();
            match says.get_mut(1) {
                Some(left) if *left > 1.0 => {
                    *left -= 1.0;
                    tick.set(SAYS, unit, &says);
                }
                _ => tick.remove(SAYS, unit),
            }
        }
        for unit in tick.entities(DRIVER) {
            let Some(player) = driver(tick, unit) else {
                continue;
            };
            let line = tick.action(player, SAY);
            if line == HUSH {
                tick.remove(SAYS, unit);
            } else if line >= 1.0 && math::floor(line) == line {
                tick.set(SAYS, unit, &[line, SHOWS]);
            }
            if let Some([kind, a, b]) = decision(tick, unit, player) {
                if tick.get(DECISION, unit).is_none() {
                    let kept = tick
                        .get(TARGETS, unit)
                        .map_or_else(|| [0.0].to_vec(), |targets| [&[1.0][..], &targets].concat());
                    tick.set(KEPT, unit, &kept);
                }
                tick.set(DECISION, unit, &[kind, a, b, HOLDS]);
            }
        }
        for unit in tick.entities(DECISION) {
            hold(tick, unit);
        }
    }
}

/// The player that drives `unit`, if it is one that plays.
fn driver(tick: &Tick, unit: Entity) -> Option<u32> {
    let value = *tick.get(DRIVER, unit)?.first()?;
    let player = value as u32;
    (f64::from(player) == value && player < tick.players()).then_some(player)
}

/// The new decision that `player` sends for `unit`, if it sends one that the unit can take. A way
/// outside -1 to 1, or a target that it doesn't perceive or that is dead, is none.
fn decision(tick: &mut Tick, unit: Entity, player: u32) -> Option<[f64; 3]> {
    let kind = tick.action(player, DECIDE);
    if kind == WALK {
        let way = [tick.action(player, WALK_X), tick.action(player, WALK_Z)];
        way.iter()
            .all(|v| (-1.0..=1.0).contains(v))
            .then_some([WALK, way[0], way[1]])
    } else if kind == CHASE {
        let value = tick.action(player, TARGET);
        let target = entity(value)?;
        let perceives = perceived(tick, unit).contains(&value);
        (target != unit && perceives && !tick.has_tag(target, DEAD)).then_some([CHASE, value, 0.0])
    } else if kind == STAND {
        Some([STAND, 0.0, 0.0])
    } else {
        None
    }
}

/// Whom `unit` perceives: its `chase_targets`, or while a decision holds, those it kept.
fn perceived(tick: &Tick, unit: Entity) -> Vec<f64> {
    if tick.get(DECISION, unit).is_some() {
        let kept = tick.get(KEPT, unit).unwrap_or_default();
        return kept.into_iter().skip(1).collect();
    }
    tick.get(TARGETS, unit).unwrap_or_default()
}

/// What the decision of `unit` wrote into `chase_targets` last tick: its target and [`OURS`] for
/// a chase, and nothing otherwise.
fn ours(tick: &Tick, unit: Entity) -> Option<Vec<f64>> {
    let decision = tick.get(DECISION, unit)?;
    (decision.first() == Some(&CHASE))
        .then(|| [decision.get(1).copied().unwrap_or(-1.0), OURS].to_vec())
}

/// Keeps what somebody else wrote into `chase_targets` while the decision of `unit` holds, such as
/// a perception, to give it back when the decision ends. Anything but what the decision wrote is
/// theirs, also a removal during a chase.
fn keep(tick: &mut Tick, unit: Entity) {
    let targets = tick.get(TARGETS, unit);
    if targets == ours(tick, unit) {
        return;
    }
    let kept = targets.map_or_else(|| [0.0].to_vec(), |targets| [&[1.0][..], &targets].concat());
    tick.set(KEPT, unit, &kept);
}

/// Does what the decision of `unit` says for one tick, or ends it.
fn hold(tick: &mut Tick, unit: Entity) {
    let decision = tick.get(DECISION, unit).unwrap_or_default();
    let &[kind, a, b, left] = decision.as_slice() else {
        end(tick, unit);
        return;
    };
    let target = (kind == CHASE).then(|| entity(a)).flatten();
    let over = left <= 0.0
        || tick.get(DRIVER, unit).is_none()
        || tick.has_tag(unit, DEAD)
        || target.is_some_and(|t| tick.has_tag(t, DEAD));
    if over {
        end(tick, unit);
        return;
    }
    let velocity = tick.velocity(unit);
    if target.is_some() {
        tick.set(TARGETS, unit, &[a, OURS]);
    } else {
        tick.remove(TARGETS, unit);
        let [x, z] = if kind == WALK { [a, b] } else { [0.0, 0.0] };
        let length = math::sqrt(x * x + z * z);
        if length > 0.0 {
            tick.set(FACING, unit, &[x / length, z / length]);
        }
        // Longer than 1 is no faster.
        let scale = tick.attribute(unit, SPEED) / math::max(length, 1.0);
        tick.set_velocity(unit, [x * scale, velocity[1], z * scale]);
    }
    tick.set(DECISION, unit, &[kind, a, b, left - 1.0]);
}

/// Ends the decision of `unit`: it stands, and gets back the `chase_targets` it had.
fn end(tick: &mut Tick, unit: Entity) {
    let kept = tick.get(KEPT, unit).unwrap_or_default();
    match kept.split_first() {
        Some((had, targets)) if *had == 1.0 => tick.set(TARGETS, unit, targets),
        _ => tick.remove(TARGETS, unit),
    }
    tick.remove(KEPT, unit);
    tick.remove(DECISION, unit);
    let velocity = tick.velocity(unit);
    tick.set_velocity(unit, [0.0, velocity[1], 0.0]);
}

/// An entity as a number of a component. Exact below 2^53, which holds every entity of a world.
fn number(entity: Entity) -> f64 {
    entity as f64
}

/// The entity that a number names, if it is a whole number that comes back as itself.
fn entity(value: f64) -> Option<Entity> {
    let entity = value as Entity;
    (value >= 0.0 && number(entity) == value).then_some(entity)
}
