//! Who sees a hostile walks towards it (the behavior `ChaseSpeed`).
//!
//! Each tick, a goblin that sees somebody faces the nearest one it sees and walks there along the
//! ground, until it is `Reach` away. There it tries its attacks on it: the abilities of its behavior,
//! such as `GoblinClawAbility`. One on cooldown doesn't start. Whom it sees changes only when it looks, see
//! [`perception`](crate::perception). Without anybody in sight it stands, and faces where it last
//! walked. The dead stand.
//!
//! A character that somebody drives does what its decision says instead, while it holds, see
//! [`minds`](crate::minds).

use crate::game::Rules;
use crate::minds::{Minds, Order};
use crate::perception::{Aware, Facing};
use kepler_ecs::{Entity, Resource, World};
use kepler_physics::TICK;
use kepler_ugas::{Anchor, TagId, activate_by_name};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const DEAD: &str = "State.Dead";

/// How far inside `Reach` a chaser stops, in metres.
const INSIDE: f64 = 0.01;

/// How fast each one walks by itself in this tick, along X and Z, in m/s. Who stands has none.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Strides(pub BTreeMap<Entity, [f32; 2]>);

impl Resource for Strides {
    const NAME: &str = "arena.strides";
}

/// Whom `observer` chases, and the way there: the nearest one it sees, and of two as near the one
/// made first (UGAS §17.2).
pub(crate) fn target(world: &World, observer: Entity) -> Option<(Entity, [f64; 3])> {
    let anchors = world.read::<Anchor>();
    let from = anchors.get(observer)?.position;
    let seen = world.resource::<Aware>().seen_by(observer);
    let mut nearest: Option<(f64, u64, Entity, [f64; 3])> = None;
    for target in seen {
        let (Some(anchor), Some(view)) = (anchors.get(target), kepler_ugas::view(world, target))
        else {
            continue;
        };
        // It may have died since the observer last looked.
        if view.all_tag_count(TagId::of(DEAD)) > 0 {
            continue;
        }
        let way = [0, 1, 2].map(|i| anchor.position[i] - from[i]);
        let distance = way.iter().map(|v| v * v).sum::<f64>();
        let born = view.born();
        let is_nearer = nearest.is_none_or(|(least, first, ..)| {
            distance < least || (distance == least && born < first)
        });
        if is_nearer {
            nearest = Some((distance, born, target, way));
        }
    }
    nearest.map(|(.., target, way)| (target, way))
}

/// The way from `observer` to `target`, if that one stands somewhere and lives. Who is down has no
/// [`Anchor`].
fn way_to(world: &World, observer: Entity, target: Entity) -> Option<(Entity, [f64; 3])> {
    let view = kepler_ugas::view(world, target)?;
    if view.all_tag_count(TagId::of(DEAD)) > 0 {
        return None;
    }
    let anchors = world.read::<Anchor>();
    let (from, to) = (
        anchors.get(observer)?.position,
        anchors.get(target)?.position,
    );
    Some((target, [0, 1, 2].map(|i| to[i] - from[i])))
}

/// Finds each one's stride and turns it to whom it chases.
pub(crate) fn update(world: &mut World) {
    let rules = Rules::of(world);
    let dead = TagId::of(DEAD);
    let tick = world.tick();
    // Only decisions that hold and words that show stay in the state.
    world
        .resource_mut::<Minds>()
        .0
        .retain(|_, mind| mind.forget(tick));
    let minds = world.resource::<Minds>().0.clone();
    let mut strides = BTreeMap::new();
    for (&chaser, behavior) in &rules.behaviors {
        let Some(speed) = behavior.chase_speed else {
            continue;
        };
        let is_dead = kepler_ugas::view(world, chaser).is_none_or(|v| v.all_tag_count(dead) > 0);
        if is_dead {
            continue;
        }
        let decided = minds
            .get(&chaser)
            .and_then(|mind| mind.holds)
            .map(|h| h.order);
        let chase = match decided {
            Some(Order::Stand) => continue,
            Some(Order::Walk(way)) => {
                walk(world, &mut strides, chaser, way, speed);
                continue;
            }
            // Somebody who went down can't be chased, so it does what it does by itself.
            Some(Order::Chase(target)) => way_to(world, chaser, target),
            None => None,
        };
        let Some((target, [x, _, z])) = chase.or_else(|| target(world, chaser)) else {
            continue;
        };
        let along = kepler_math::f64::sqrt(x * x + z * z);
        // Right above or below: there is no way to face.
        if along == 0.0 {
            continue;
        }
        world.insert(chaser, Facing([x, 0.0, z]));
        if along > behavior.reach {
            // No further than `Reach` in this tick, and a little inside it, so that the rounding
            // of the physics doesn't keep it just outside.
            let left = (along - behavior.reach + INSIDE) / f64::from(TICK);
            let speed = kepler_math::f64::min(speed, left);
            #[expect(clippy::cast_possible_truncation, reason = "`Setup` caps the speed")]
            let stride = [x, z].map(|v| (v / along * speed) as f32);
            strides.insert(chaser, stride);
        } else {
            for attack in &behavior.attacks {
                // One that can't start now, such as one on cooldown, is no error.
                let _ = activate_by_name(world, chaser, attack.ability, Some(target));
            }
        }
    }
    world.resource_mut::<Strides>().0 = strides;
}

/// Walks a driven character the way it decided, and turns it there.
fn walk(
    world: &mut World,
    strides: &mut BTreeMap<Entity, [f32; 2]>,
    chaser: Entity,
    [x, z]: [f32; 2],
    speed: f64,
) {
    let (x, z) = (f64::from(x), f64::from(z));
    let length = kepler_math::f64::sqrt(x * x + z * z);
    if length == 0.0 {
        return;
    }
    world.insert(chaser, Facing([x, 0.0, z]));
    // As for the player: longer than 1 isn't faster.
    let scale = speed / kepler_math::f64::max(length, 1.0);
    #[expect(clippy::cast_possible_truncation, reason = "`Setup` caps the speed")]
    let stride = [x, z].map(|v| (v * scale) as f32);
    strides.insert(chaser, stride);
}
