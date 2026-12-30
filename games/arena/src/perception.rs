//! Who sees whom (UGAS §17.5).
//!
//! Each controller whose behavior has `SightRange` looks every [`PERIOD`] ticks: at the hostile
//! controllers within that range, at most `SightHalfAngle` degrees from where it faces, and in sight.
//! It gets one `PerceivingEffect` for each one it sees, and so the tag `State.Perceiving`, and loses
//! the effect when it no longer sees it. Who is dead sees nothing and is seen by nobody.
//!
//! All of it is in the world: the effects, which way each one faces, and which effect is for whom.

use crate::behavior::Behavior;
use crate::game::{Rules, middle};
use kepler_ecs::{Component, Entity, Resource, World};
use kepler_physics::Physics;
use kepler_spatial::{SpatialFilter, line_of_sight, overlap_cone};
use kepler_ugas::content::Affiliation;
use kepler_ugas::{Anchor, EffectSpec, Handle, TagId, apply, remove};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Ticks between two looks of one observer: 83 ms, inside the 50 to 100 ms of UGAS §10.6. Observers
/// look at different ticks, by their creation order.
pub const PERIOD: u64 = 5;

/// Which way an observer looks whose placement has no rotation: +Z. In the arena, that is away from
/// the player, towards the lava.
pub const START_FACING: [f64; 3] = [0.0, 0.0, 1.0];

/// Which way an observer with this rotation looks at the start, along the ground: +Z turned by the
/// quaternion x, y, z, w, without its height. `None` if that leaves no way, as when it looks straight
/// up or down.
pub(crate) fn start_facing(rotation: Option<[f64; 4]>) -> Option<[f64; 3]> {
    let Some([x, y, z, w]) = rotation else {
        return Some(START_FACING);
    };
    // The third column of the rotation matrix, times the squared length of the quaternion, which
    // needn't be 1.
    let facing = [2.0 * (x * z + w * y), 0.0, w * w - x * x - y * y + z * z];
    let along = facing[0] * facing[0] + facing[2] * facing[2];
    (along.is_finite() && along > 0.0).then_some(facing)
}

const DEAD: &str = "State.Dead";

/// Which way an observer looks, along the ground. Not of length one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Facing(pub [f64; 3]);

impl Component for Facing {
    const NAME: &str = "arena.facing";
}

/// For each observer and each one it sees, the effect that says so. The lowest observer first.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Aware(BTreeMap<(Entity, Entity), Handle>);

impl Resource for Aware {
    const NAME: &str = "arena.aware";
}

impl Aware {
    fn of(&self, observer: Entity) -> impl Iterator<Item = (Entity, Handle)> + '_ {
        let own = self.0.iter().filter(move |((o, _), _)| *o == observer);
        own.map(|((_, target), handle)| (*target, *handle))
    }

    /// Whom an observer sees, the lowest entity first.
    pub fn seen_by(&self, observer: Entity) -> Vec<Entity> {
        self.of(observer).map(|(target, _)| target).collect()
    }

    /// Who sees a target, the lowest entity first.
    pub fn observers_of(&self, target: Entity) -> Vec<Entity> {
        let theirs = self.0.keys().filter(move |(_, t)| *t == target);
        theirs.map(|(observer, _)| *observer).collect()
    }

    /// The effects of an observer that say whom it sees.
    pub fn handles(&self, observer: Entity) -> Vec<Handle> {
        self.of(observer).map(|(_, handle)| handle).collect()
    }
}

/// Whether an observer looks at this tick.
fn is_due(tick: u64, born: u64) -> bool {
    (tick + born).is_multiple_of(PERIOD)
}

/// Whom `observer` sees now, in creation order. Nobody without a range, or if it is dead.
fn sees(world: &World, observer: Entity, behavior: &Behavior) -> Vec<Entity> {
    let Some(range) = behavior.sight_range else {
        return vec![];
    };
    let dead = TagId::of(DEAD);
    let is_dead = kepler_ugas::view(world, observer).is_none_or(|v| v.all_tag_count(dead) > 0);
    let anchor = world.read::<Anchor>().get(observer).copied();
    let (false, Some(Anchor { position })) = (is_dead, anchor) else {
        return vec![];
    };
    let facing = world
        .read::<Facing>()
        .get(observer)
        .map_or(START_FACING, |f| f.0);
    let filter = SpatialFilter {
        exclude_tags: vec![dead],
        affiliation: Affiliation::Hostile,
        ..SpatialFilter::default()
    };
    let half = behavior.sight_half_angle;
    // `Setup` checked the numbers, so only a facing without length fails.
    let Ok(near) = overlap_cone(world, observer, position, facing, range, half, &filter) else {
        return vec![];
    };
    let physics = world.part::<Physics>(Physics::NAME);
    let anchors = world.read::<Anchor>();
    // Only what has no controller hides: the ground, and walls one day. Not another goblin.
    let occludes = |e: Entity| kepler_ugas::view(world, e).is_none();
    let eyes = middle(position);
    near.into_iter()
        .filter(|target| {
            let to = middle(anchors.get(*target).expect("found by its anchor").position);
            line_of_sight(&physics, eyes, to, occludes).unwrap_or(false)
        })
        .collect()
}

/// Lets each observer that is due look, then applies and removes the effect that grants
/// `State.Perceiving`.
pub(crate) fn update(world: &mut World) {
    let rules = Rules::of(world);
    // Of an observer that is gone, nothing is left to remove. Nor of an effect that ended by itself,
    // such as one with a duration: the next look applies a new one.
    let mut aware = std::mem::take(&mut world.resource_mut::<Aware>().0);
    aware.retain(|(observer, _), handle| {
        kepler_ugas::view(world, *observer).is_some_and(|v| v.handles().any(|h| h == *handle))
    });
    world.resource_mut::<Aware>().0 = aware;
    let Some(effect) = rules.perceiving.map(EffectSpec::new) else {
        return;
    };
    let tick = world.tick();
    for (&observer, behavior) in &rules.behaviors {
        let due = kepler_ugas::view(world, observer).is_some_and(|v| is_due(tick, v.born()));
        if !due {
            continue;
        }
        let now = sees(world, observer, behavior);
        let before = world.resource::<Aware>().seen_by(observer);
        for target in before.iter().filter(|t| !now.contains(t)) {
            let handle = world.resource::<Aware>().0[&(observer, *target)];
            // A removal that fails changed nothing. The next look tries again.
            if remove(world, observer, handle).is_ok() {
                world.resource_mut::<Aware>().0.remove(&(observer, *target));
            }
        }
        for target in now.into_iter().filter(|t| !before.contains(t)) {
            // An observer that can't take the effect is aware of nobody.
            if let Ok(application) = apply(world, observer, effect) {
                let mut aware = world.resource_mut::<Aware>();
                aware.0.insert((observer, target), application.handle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_observer_looks_once_in_a_period() {
        for born in 0..12 {
            let due: Vec<u64> = (0..3 * PERIOD).filter(|t| is_due(*t, born)).collect();
            assert_eq!(due.len(), 3, "{born}");
            assert!(due.windows(2).all(|w| w[1] - w[0] == PERIOD), "{due:?}");
        }
        assert!(is_due(0, 0) && is_due(PERIOD - 1, 1) && !is_due(1, 0));
    }

    #[test]
    fn a_rotation_turns_the_start_facing() {
        let half = core::f64::consts::FRAC_1_SQRT_2;
        assert_eq!(start_facing(None), Some(START_FACING));
        assert_eq!(start_facing(Some([0.0, 0.0, 0.0, 1.0])), Some(START_FACING));
        // Half a turn about Y, of length 2: the length doesn't change the way.
        assert_eq!(
            start_facing(Some([0.0, 2.0, 0.0, 0.0])),
            Some([0.0, 0.0, -4.0])
        );
        // A quarter turn about Y: +Z goes to +X.
        let quarter = start_facing(Some([0.0, half, 0.0, half])).unwrap();
        assert!(
            (quarter[0] - 1.0).abs() < 1e-12 && quarter[2].abs() < 1e-12,
            "{quarter:?}"
        );
        // A quarter turn about X looks straight down, and nothing turns about nothing.
        assert_eq!(
            start_facing(Some([half, 0.0, 0.0, half])).map(|f| f[0]),
            None
        );
        assert_eq!(start_facing(Some([0.0; 4])), None);
        assert_eq!(start_facing(Some([1e300, 0.0, 1e300, 0.0])), None);
    }
}
