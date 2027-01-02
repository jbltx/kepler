//! Walks each agent towards the nearest living one that it perceives, along the ground, until it is
//! `ChaseReach` away. Whoever writes `chase_targets` says whom it perceives: a perception block, a
//! decision of a session, or the game. Without a component, the system leaves an agent alone.

use kepler_sdk::math;
use kepler_sdk::{Access, Entity, System, Tick, component};

/// `[entity, …]`: whom the agent perceives, each entity as a number. Only read.
const TARGETS: &str = "chase_targets";
/// `[x, z]`, of length one: where the agent last turned to.
const FACING: &str = "chase_facing";
/// `[entity]`: whom the agent is within reach of. Gone while it isn't within reach of anybody.
const REACHED: &str = "chase_reached";

const SPEED: &str = "ChaseSpeed";
const REACH: &str = "ChaseReach";
/// Who has it neither chases nor is chased.
const DEAD: &str = "State.Dead";

/// The length of a tick, in seconds: the runtime ticks 60 times a second.
const TICK: f64 = 1.0 / 60.0;
/// How far inside its reach an agent stops, in metres, so that the rounding of the physics doesn't
/// keep it just outside.
const INSIDE: f64 = 0.01;

pub struct Chase;

impl System for Chase {
    const READS: &'static [Access] = &[component(TARGETS)];
    const WRITES: &'static [Access] = &[component(FACING), component(REACHED)];

    fn run(tick: &mut Tick) {
        // Who perceives nobody any more reaches nobody either.
        for left in tick.entities(REACHED) {
            if tick.get(TARGETS, left).is_none() {
                tick.remove(REACHED, left);
            }
        }
        for chaser in tick.entities(TARGETS) {
            let velocity = tick.velocity(chaser);
            // It keeps falling, but walks no more by itself.
            let stand = [0.0, velocity[1], 0.0];
            let found = if tick.has_tag(chaser, DEAD) {
                None
            } else {
                nearest(tick, chaser)
            };
            let Some((target, [x, _, z])) = found else {
                tick.remove(REACHED, chaser);
                tick.set_velocity(chaser, stand);
                continue;
            };
            let along = math::sqrt(x * x + z * z);
            let reach = math::max(tick.attribute(chaser, REACH), 0.0);
            // Right above or below, there is no way to turn or walk: it keeps the way it faced,
            // and stands. It still reaches whom it stands under or on.
            let way = (along > 0.0).then(|| [x / along, z / along]);
            if let Some(way) = way {
                tick.set(FACING, chaser, &way);
            }
            match way {
                Some([x, z]) if along > reach => {
                    // No further than its reach in this tick, and a little inside it, but never past
                    // whom it chases.
                    let left = (along - reach + math::min(INSIDE, reach)) / TICK;
                    let speed = math::max(math::min(tick.attribute(chaser, SPEED), left), 0.0);
                    tick.remove(REACHED, chaser);
                    tick.set_velocity(chaser, [x * speed, velocity[1], z * speed]);
                }
                _ if along <= reach => {
                    tick.set(REACHED, chaser, &[number(target)]);
                    tick.set_velocity(chaser, stand);
                }
                _ => {
                    tick.remove(REACHED, chaser);
                    tick.set_velocity(chaser, stand);
                }
            }
        }
    }
}

/// The nearest living one that `chaser` perceives, and the way there. Of two as near, the lower
/// entity.
fn nearest(tick: &Tick, chaser: Entity) -> Option<(Entity, [f64; 3])> {
    let from = tick.pose(chaser).position;
    let targets = tick.get(TARGETS, chaser).unwrap_or_default();
    let mut found: Option<(f64, Entity, [f64; 3])> = None;
    for target in targets.into_iter().filter_map(entity) {
        if target == chaser || tick.has_tag(target, DEAD) {
            continue;
        }
        let to = tick.pose(target).position;
        let way = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let distance = way[0] * way[0] + way[1] * way[1] + way[2] * way[2];
        let is_nearer = found.is_none_or(|(least, first, _)| {
            distance < least || (distance == least && target < first)
        });
        if is_nearer {
            found = Some((distance, target, way));
        }
    }
    found.map(|(_, target, way)| (target, way))
}

/// An entity as a number of a component. Exact below 2^53, which holds every entity of a world.
fn number(entity: Entity) -> f64 {
    entity as f64
}

/// The entity that a number of a component names, if it is a whole number that comes back as
/// itself.
fn entity(value: f64) -> Option<Entity> {
    let entity = value as Entity;
    (value >= 0.0 && number(entity) == value).then_some(entity)
}
