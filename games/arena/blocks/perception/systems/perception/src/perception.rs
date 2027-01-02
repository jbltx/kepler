//! Who sees whom. Every [`PERIOD`] ticks, each observer looks: at those of another side within
//! `SightRange`, at most `SightHalfAngle` degrees from where it faces, and in sight. It holds one
//! `PerceivingEffect` for each one it sees, and so the tag `State.Perceiving`, and loses that effect
//! when it no longer sees them. Who is dead sees nothing and is seen by nobody.
//!
//! All of it is in the world: whom each observer sees, and the handle of the effect for each.

use kepler_sdk::prelude::Vec;

use kepler_sdk::math;
use kepler_sdk::{Access, EffectHandle, Entity, System, Tick, component, resource};

/// `[side]`: which side an entity is on. Only those with a side see or are seen. Only read.
const SIDE: &str = "perception_side";
/// `[x, z]`: where an observer looks, along the ground. It makes the entity an observer. Only read.
const FACING: &str = "perception_facing";
/// The chase block's `[x, z]`: where the agent last turned to. It wins over [`FACING`]. Only read.
const TURNED: &str = "chase_facing";
/// `[entity, …]`: whom the observer sees, the lowest first.
const SEEN: &str = "perception_seen";
/// `[handle, …]`: the effect for each one in [`SEEN`], in the same order.
const HANDLES: &str = "perception_handles";
/// The chase block's. Each look writes [`SEEN`] there too, also when it is empty.
const TARGETS: &str = "chase_targets";
/// `[n]`: the ticks since the start, modulo [`PERIOD`].
const CLOCK: &str = "perception_clock";

const RANGE: &str = "SightRange";
const HALF_ANGLE: &str = "SightHalfAngle";
const EFFECT: &str = "PerceivingEffect";
/// Who has it sees nothing and is seen by nobody.
const DEAD: &str = "State.Dead";

/// Ticks between two looks of one observer: 83 ms. Observers look at different ticks, by their
/// entity.
pub const PERIOD: u64 = 5;
/// The longest sight, in metres.
const LONGEST: f64 = 1000.0;
/// The shortest sight, in metres: the physics refuses a smaller sphere, which the cone starts from.
/// A shorter one sees nobody.
const SHORTEST: f64 = 0.001;

pub struct Perception;

impl System for Perception {
    const READS: &'static [Access] = &[component(SIDE), component(FACING), component(TURNED)];
    const WRITES: &'static [Access] = &[
        component(SEEN),
        component(HANDLES),
        component(TARGETS),
        resource(CLOCK),
    ];

    fn run(tick: &mut Tick) {
        let clock = tick.resource(CLOCK).first().map_or(0, |n| *n as u64);
        tick.set_resource(CLOCK, &[((clock + 1) % PERIOD) as f64]);
        // Who is no observer any more sees nobody.
        for observer in tick.entities(SEEN) {
            let is_observer =
                tick.get(FACING, observer).is_some() && tick.get(SIDE, observer).is_some();
            if !is_observer {
                for (_, handle) in seen(tick, observer) {
                    tick.remove_effect_by_handle(observer, handle);
                }
                tick.remove(SEEN, observer);
                tick.remove(HANDLES, observer);
                tick.set(TARGETS, observer, &[]);
            }
        }
        for observer in tick.query(&[FACING, SIDE]) {
            if !is_due(clock, observer) {
                continue;
            }
            let now = sees(tick, observer);
            let before = seen(tick, observer);
            let mut kept = Vec::new();
            for (target, handle) in before {
                if now.contains(&target) {
                    kept.push((target, handle));
                } else {
                    tick.remove_effect_by_handle(observer, handle);
                }
            }
            for target in now {
                if kept.iter().any(|(t, _)| *t == target) {
                    continue;
                }
                // An observer that can't take the effect isn't aware of that one.
                if let Some(handle) = tick.apply_effect(observer, EFFECT) {
                    kept.push((target, handle));
                }
            }
            kept.sort_unstable_by_key(|(target, _)| *target);
            let targets: Vec<f64> = kept.iter().map(|(t, _)| number(*t)).collect();
            let handles: Vec<f64> = kept.iter().map(|(_, h)| number(*h)).collect();
            tick.set(SEEN, observer, &targets);
            tick.set(HANDLES, observer, &handles);
            tick.set(TARGETS, observer, &targets);
        }
    }
}

/// Whether an observer looks at this tick: once in [`PERIOD`] ticks, not all at the same one.
fn is_due(clock: u64, observer: Entity) -> bool {
    (clock + observer % PERIOD).is_multiple_of(PERIOD)
}

/// Whom `observer` sees with the effect for each, as the world holds it.
fn seen(tick: &Tick, observer: Entity) -> Vec<(Entity, EffectHandle)> {
    let targets = tick.get(SEEN, observer).unwrap_or_default();
    let handles = tick.get(HANDLES, observer).unwrap_or_default();
    let pairs = targets.into_iter().zip(handles);
    pairs
        .filter_map(|(t, h)| Some((whole(t)?, whole(h)?)))
        .collect()
}

/// Whom `observer` sees now, the lowest first. Nobody if it is dead, or faces no way.
fn sees(tick: &Tick, observer: Entity) -> Vec<Entity> {
    if tick.has_tag(observer, DEAD) {
        return Vec::new();
    }
    let range = math::min(tick.attribute(observer, RANGE), LONGEST);
    let degrees = math::max(tick.attribute(observer, HALF_ANGLE), 0.0);
    let half = math::min(
        degrees / 180.0 * core::f64::consts::PI,
        core::f64::consts::PI,
    );
    let facing = tick
        .get(TURNED, observer)
        .or_else(|| tick.get(FACING, observer))
        .unwrap_or_default();
    let (Some(&x), Some(&z)) = (facing.first(), facing.get(1)) else {
        return Vec::new();
    };
    let faces = x * x + z * z;
    if !(range >= SHORTEST && faces > 0.0 && faces.is_finite()) {
        return Vec::new();
    }
    let side = tick.get(SIDE, observer);
    let eyes = tick.pose(observer).position;
    let near = tick.overlap_cone(eyes, [x, 0.0, z], range, half);
    near.into_iter()
        .filter(|&target| {
            let other = tick.get(SIDE, target);
            target != observer
                && other.is_some()
                && other != side
                && !tick.has_tag(target, DEAD)
                && tick.sees(observer, target)
        })
        .collect()
}

/// An entity or a handle as a number of a component. Exact below 2^53, which holds every one.
fn number(value: u64) -> f64 {
    value as f64
}

/// The entity or handle that a number of a component names, if it is a whole number that comes
/// back as itself.
fn whole(value: f64) -> Option<u64> {
    let whole = value as u64;
    (value >= 0.0 && number(whole) == value).then_some(whole)
}
