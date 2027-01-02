//! Each tick, every unit whose move is active touches others with the shapes of the move's set. Each
//! one it touches for the first time in this move takes `Hit<set>Effect`, or
//! `Hit<set>GuardedEffect` while it has `HitGuard`, and a push ahead of the unit.
//!
//! It finds every hit of the tick before it applies one, so two units that hit each other in one
//! tick both take it, whatever the order of the players.

use kepler_sdk::prelude::{Vec, format, vec};
use kepler_sdk::{Access, Entity, Pose, System, Tick, component, math};

/// `[set, x, y, z, radius]` for each sphere the unit carries: at `[x, y, z]` from the unit's centre,
/// in the unit's own frame, so that `[0, 0, 1]` is 1 m ahead. Only read.
const SPHERES: &str = "hits_spheres";
/// `[set, x, y, z, half x, half y, half z]` for each box the unit carries, placed as a sphere is,
/// and turned as the unit is. Only read.
const BOXES: &str = "hits_boxes";
/// `[]`: the entity can be hit. `[0]`: it can be hit, but no push moves it, as a body that physics
/// doesn't move needs. Only read.
const TARGET: &str = "hits_target";
/// `[set, entity, ...]`: the set of the move the unit does, and whom it hit in it. The block's own.
const DONE: &str = "hits_done";

/// The moves block's tag of the part in which the shapes touch.
const ACTIVE: &str = "MovePart.Active";
/// The attribute that says which shapes touch, and which effects they apply: 0 for none.
const SET: &str = "HitSet";
/// The attribute that says how fast a hit pushes, in metres per second.
const PUSH: &str = "HitPush";
/// The tag of a unit that guards.
const GUARD: &str = "HitGuard";

const SPHERE: usize = 5;
const BOX: usize = 7;
/// Ahead of a unit, in its own frame: along +Z, as a placement without a rotation faces.
const AHEAD: [f64; 3] = [0.0, 0.0, 1.0];
/// The fastest velocity that the block sets, fall included: physics refuses one above 500 m/s,
/// checked in `f32`, whose rounding may add a few parts in ten million.
const FASTEST: f64 = 500.0 * (1.0 - 1e-6);

/// How much of a unit's way ahead must lie along the ground for a push. What rounding leaves of a
/// unit that faces right up or down is less, and has no meaning as a direction.
const LEVEL: f64 = 1e-4;

pub struct Hits;

/// One hit, found before any is applied.
struct Landed {
    target: Entity,
    effect: &'static str,
    set: u64,
    /// Along the ground, in metres per second.
    push: [f64; 2],
}

impl System for Hits {
    const READS: &'static [Access] = &[component(SPHERES), component(BOXES), component(TARGET)];
    const WRITES: &'static [Access] = &[component(DONE)];

    fn run(tick: &mut Tick) {
        let mut units = tick.entities(SPHERES);
        units.extend(tick.entities(BOXES));
        units.extend(tick.entities(DONE));
        units.sort_unstable();
        units.dedup();

        let mut landed = Vec::new();
        for unit in units {
            let Some(set) = active_set(tick, unit) else {
                tick.remove(DONE, unit);
                continue;
            };
            let mut done = tick.get(DONE, unit).unwrap_or_default();
            // Another set is another move.
            if done.first().copied() != Some(set as f64) {
                done = vec![set as f64];
            }
            let pose = tick.pose(unit);
            let push = push(tick, unit, pose);
            for target in touched(tick, unit, set, pose) {
                let number = target as f64;
                if done[1..].contains(&number) {
                    continue;
                }
                done.push(number);
                // Physics refuses the velocity of a body that doesn't move, and the SDK can't tell
                // which one that is: the game says so.
                let still = tick.get(TARGET, target).and_then(|v| v.first().copied()) == Some(0.0);
                let effect = if tick.has_tag(target, GUARD) {
                    "Guarded"
                } else {
                    ""
                };
                landed.push(Landed {
                    target,
                    effect,
                    set,
                    push: if still { [0.0, 0.0] } else { push },
                });
            }
            tick.set(DONE, unit, &done);
        }

        // Pushes that meet in one target add up, so that no order of the hits wins.
        let mut pushed: Vec<(Entity, [f64; 2])> = Vec::new();
        for hit in &landed {
            // A rule of the effect may refuse it, such as a tag that blocks it: that is the game's.
            let _ = tick.apply_effect(hit.target, &format!("Hit{}{}Effect", hit.set, hit.effect));
            if hit.push != [0.0, 0.0] {
                match pushed.iter_mut().find(|(t, _)| *t == hit.target) {
                    Some((_, sum)) => *sum = [sum[0] + hit.push[0], sum[1] + hit.push[1]],
                    None => pushed.push((hit.target, hit.push)),
                }
            }
        }
        for (target, [x, z]) in pushed {
            let [_, y, _] = tick.velocity(target);
            let [x, z] = within(x, z, FASTEST * FASTEST - y * y);
            tick.set_velocity(target, [x, y, z]);
        }
    }
}

/// The set of the unit's move while it is active, if it has one.
fn active_set(tick: &Tick, unit: Entity) -> Option<u64> {
    if !tick.has_tag(unit, ACTIVE) {
        return None;
    }
    let value = tick.attribute(unit, SET);
    let set = value as u64;
    if value < 0.0 || set as f64 != value {
        panic!(
            "hits: entity {unit} has `{SET}` {value}: give it a whole number, 1 or more for a set \
             of its shapes or 0 for none, as blocks/hits/KB.md says"
        );
    }
    (set > 0).then_some(set)
}

/// The push of each hit of the unit, along the ground ahead of it.
fn push(tick: &Tick, unit: Entity, pose: Pose) -> [f64; 2] {
    let speed = tick.attribute(unit, PUSH);
    let [x, _, z] = turn(pose.rotation, AHEAD);
    let along = math::sqrt(x * x + z * z);
    // A unit turned to face right up or down has no way ahead on the ground: it pushes nobody.
    if speed == 0.0 || along < LEVEL {
        return [0.0, 0.0];
    }
    [x / along * speed, z / along * speed]
}

/// The entities that can be hit, other than the unit, that a shape of `set` touches, the lowest
/// first.
fn touched(tick: &Tick, unit: Entity, set: u64, pose: Pose) -> Vec<Entity> {
    let mut found = Vec::new();
    for shape in records(tick, unit, SPHERES, SPHERE, "[set, x, y, z, radius]") {
        if shape[0] == set as f64 {
            let centre = place(pose, [shape[1], shape[2], shape[3]]);
            found.extend(tick.overlap_sphere(centre, shape[4]));
        }
    }
    let each = "[set, x, y, z, half x, half y, half z]";
    for shape in records(tick, unit, BOXES, BOX, each) {
        if shape[0] == set as f64 {
            let centre = place(pose, [shape[1], shape[2], shape[3]]);
            let half = [shape[4], shape[5], shape[6]];
            found.extend(tick.overlap_box(centre, half, pose.rotation));
        }
    }
    found.sort_unstable();
    found.dedup();
    found.retain(|&e| e != unit && tick.get(TARGET, e).is_some());
    found
}

/// The records of `size` numbers in a component of the unit, whose sizes are above 0.
fn records(tick: &Tick, unit: Entity, name: &str, size: usize, each: &str) -> Vec<Vec<f64>> {
    let all = tick.get(name, unit).unwrap_or_default();
    if !all.len().is_multiple_of(size) {
        panic!(
            "hits: `{name}` of entity {unit} holds {} numbers: give {size} for each shape, \
             {each}, as blocks/hits/KB.md says",
            all.len()
        );
    }
    let records: Vec<Vec<f64>> = all.chunks(size).map(<[f64]>::to_vec).collect();
    for shape in &records {
        if shape[4..].iter().any(|&s| s.is_nan() || s <= 0.0) {
            panic!(
                "hits: `{name}` of entity {unit} has a shape of set {} with a size of 0 or less: \
                 give each size above 0, {each}, as blocks/hits/KB.md says",
                shape[0]
            );
        }
    }
    records
}

/// Where a point of the unit's own frame is in the world.
fn place(pose: Pose, at: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = turn(pose.rotation, at);
    let [px, py, pz] = pose.position;
    [px + x, py + y, pz + z]
}

/// `v` turned by the quaternion `[x, y, z, w]`.
fn turn(q: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let [qx, qy, qz, qw] = q;
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let u = [qx, qy, qz];
    let c = cross(u, v);
    let t = [2.0 * c[0], 2.0 * c[1], 2.0 * c[2]];
    let d = cross(u, t);
    [
        v[0] + qw * t[0] + d[0],
        v[1] + qw * t[1] + d[1],
        v[2] + qw * t[2] + d[2],
    ]
}

/// `[x, z]`, shortened to a square length of at most `most`.
fn within(x: f64, z: f64, most: f64) -> [f64; 2] {
    let length = x * x + z * z;
    if length <= most || length == 0.0 {
        return [x, z];
    }
    let scale = math::sqrt(math::max(most, 0.0) / length);
    [x * scale, z * scale]
}
