//! Who sees a hostile walks towards it (the behavior `ChaseSpeed`).
//!
//! Each tick, a goblin that sees somebody faces the nearest one it sees and walks there along the
//! ground, until it is `Reach` away. There it tries its attacks on it: the abilities of its behavior,
//! such as `GoblinClawAbility`. One on cooldown doesn't start. Whom it sees changes only when it looks, see
//! [`perception`](crate::perception). Without anybody in sight it stands, and faces where it last
//! walked. The dead stand.

use crate::game::Rules;
use crate::perception::{Aware, Facing};
use kepler_ecs::{Entity, Resource, World};
use kepler_ugas::{Anchor, TagId, activate_by_name};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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

/// Finds each one's stride and turns it to whom it chases.
pub(crate) fn update(world: &mut World) {
    let rules = Rules::of(world);
    let dead = TagId::of("State.Dead");
    let mut strides = BTreeMap::new();
    for (&chaser, behavior) in &rules.behaviors {
        let Some(speed) = behavior.chase_speed else {
            continue;
        };
        let is_dead = kepler_ugas::view(world, chaser).is_none_or(|v| v.all_tag_count(dead) > 0);
        let Some((target, [x, _, z])) = target(world, chaser).filter(|_| !is_dead) else {
            continue;
        };
        let along = kepler_math::f64::sqrt(x * x + z * z);
        // Right above or below: there is no way to face.
        if along == 0.0 {
            continue;
        }
        world.insert(chaser, Facing([x, 0.0, z]));
        if along > behavior.reach {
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
