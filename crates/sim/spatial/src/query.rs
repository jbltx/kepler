//! Who is near, in a cone, or in sight (UGAS §17.2).
//!
//! The queries look at controllers with an [`Anchor`]: UGAS returns no other, and measures from the
//! anchor, not from the body. Their answers come in creation order, the controller made first comes
//! first (UGAS §17.2 rule 3). That isn't the order of entities, because a new entity can take the index
//! of an old one.

use kepler_ecs::{Entity, World};
use kepler_math::Vec3;
use kepler_physics::{Physics, QueryError, limits};
use kepler_ugas::content::Affiliation;
use kepler_ugas::{Anchor, TagId};

/// Which controllers a query considers, before it measures (UGAS §17.2).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpatialFilter {
    /// A candidate has each of these, or one below it: `Creature.Undead` takes
    /// `Creature.Undead.Skeleton`.
    pub require_tags: Vec<TagId>,
    /// A candidate has none of these, and none below them.
    pub exclude_tags: Vec<TagId>,
    /// Seen from the controller that asks, with the default team model of UGAS §17.2. Only `Any`,
    /// `Allied` and `SelfOnly` can return the one who asks.
    pub affiliation: Affiliation,
    /// The first ones in creation order. Zero is no limit.
    pub max_results: usize,
}

impl SpatialFilter {
    /// Whether a controller passes, seen from `observer`. `false` without a controller.
    #[must_use]
    pub fn admits(&self, world: &World, observer: Entity, candidate: Entity) -> bool {
        let own = kepler_ugas::view(world, observer).and_then(|view| view.team());
        let Some(view) = kepler_ugas::view(world, candidate) else {
            return false;
        };
        let has = |tag: &TagId| view.all_tag_count(*tag) > 0;
        self.affiliation
            .admits(own, view.team(), observer == candidate)
            && self.require_tags.iter().all(has)
            && !self.exclude_tags.iter().any(has)
    }

    /// Those that pass and are `inside`, in creation order, at most `max_results`.
    fn select(
        &self,
        world: &World,
        observer: Entity,
        inside: impl Fn([f64; 3]) -> bool,
    ) -> Vec<Entity> {
        let anchors = world.read::<Anchor>();
        let mut found: Vec<(u64, Entity)> = anchors
            .iter()
            .filter(|(entity, anchor)| {
                self.admits(world, observer, *entity) && inside(anchor.position)
            })
            .filter_map(|(entity, _)| Some((kepler_ugas::view(world, entity)?.born(), entity)))
            .collect();
        // Each controller has a number of its own.
        found.sort_unstable();
        if self.max_results > 0 {
            found.truncate(self.max_results);
        }
        found.into_iter().map(|(_, entity)| entity).collect()
    }
}

/// Controllers whose anchor is within `radius` of `center`, also exactly at that distance. `observer`
/// is the controller that asks: the affiliation of the filter is seen from it.
///
/// # Errors
/// If a number is NaN or infinite, or the radius is negative.
pub fn overlap_sphere(
    world: &World,
    observer: Entity,
    center: [f64; 3],
    radius: f64,
    filter: &SpatialFilter,
) -> Result<Vec<Entity>, QueryError> {
    check_point(center)?;
    check_range(radius)?;
    let within = |p: [f64; 3]| is_within(minus(p, center), radius);
    Ok(filter.select(world, observer, within))
}

/// Controllers whose anchor is in a cone: within `range` of the apex, and at most `half_angle_deg`
/// degrees away from `direction`, both also on the surface. The apex itself is in it. A half angle of
/// 180 is the whole sphere.
///
/// # Errors
/// If a number is NaN or infinite, the range is negative, the direction has no length, or the half
/// angle isn't from 0 to 180.
pub fn overlap_cone(
    world: &World,
    observer: Entity,
    apex: [f64; 3],
    direction: [f64; 3],
    range: f64,
    half_angle_deg: f64,
    filter: &SpatialFilter,
) -> Result<Vec<Entity>, QueryError> {
    check_point(apex)?;
    check_point(direction)?;
    check_range(range)?;
    if !half_angle_deg.is_finite() {
        return Err(QueryError::NonFinite);
    }
    if !(0.0..=180.0).contains(&half_angle_deg) {
        return Err(QueryError::Invalid("a half angle is from 0 to 180 degrees"));
    }
    // Scaled, so that its square stays finite.
    let length = largest(direction);
    if length == 0.0 {
        return Err(QueryError::Invalid("the direction has no length"));
    }
    let direction = direction.map(|v| v / length);
    let along = length_squared(direction);
    let cos = kepler_math::f64::cos(half_angle_deg.to_radians());
    let within = |p: [f64; 3]| {
        let to = minus(p, apex);
        if !is_within(to, range) {
            return false;
        }
        // Scaled like the direction, so that a tiny way doesn't round to the apex.
        let size = largest(to);
        if size == 0.0 {
            return true;
        }
        let to = to.map(|v| v / size);
        // The cosine rounds, so a target exactly on the edge, such as at 90 degrees, would be out.
        let norm = kepler_math::f64::sqrt(length_squared(to) * along);
        dot(to, direction) >= (cos - EDGE) * norm
    };
    Ok(filter.select(world, observer, within))
}

/// Whether nothing that `occludes` is on the way from `a` to `b`, as [`Physics::cast_ray`] sees it.
/// What occludes is the caller's choice, UGAS leaves it to the engine. Usually that leaves out the two
/// who look at each other. Two points closer than
/// [`limits::SMALLEST`] see each other.
///
/// # Errors
/// Those of [`Physics::cast_ray`], apart from a short way.
pub fn line_of_sight(
    physics: &Physics,
    a: Vec3,
    b: Vec3,
    occludes: impl Fn(Entity) -> bool,
) -> Result<bool, QueryError> {
    let way = b - a;
    // NaN isn't shorter, so the physics refuses it.
    if way.length() < limits::SMALLEST {
        return Ok(true);
    }
    let hits = physics.cast_ray(a, way)?;
    Ok(!hits.iter().any(|hit| occludes(hit.entity)))
}

fn check_point(point: [f64; 3]) -> Result<(), QueryError> {
    if point.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(QueryError::NonFinite)
    }
}

fn check_range(range: f64) -> Result<(), QueryError> {
    if !range.is_finite() {
        Err(QueryError::NonFinite)
    } else if range < 0.0 {
        Err(QueryError::Invalid("a range is not negative"))
    } else {
        Ok(())
    }
}

/// How far a cosine may be off: a few roundings, in the cosine, the dot product and the root.
const EDGE: f64 = 8.0 * f64::EPSILON;

/// Whether a way is at most `range` long. Scaled near the larger of the two, so that no square
/// overflows or underflows.
fn is_within(way: [f64; 3], range: f64) -> bool {
    let larger = kepler_math::f64::max(largest(way), range);
    if larger == 0.0 {
        return true;
    }
    // A way that overflowed is longer than any finite range.
    if !larger.is_finite() {
        return false;
    }
    // A power of two divides without rounding, so a target exactly at the range stays within.
    let scale = power_of_two_at_most(larger);
    let range = range / scale;
    length_squared(way.map(|v| v / scale)) <= range * range
}

/// The largest power of two that is at most `x`, a finite number above 0.
fn power_of_two_at_most(x: f64) -> f64 {
    const EXPONENT: u64 = 0x7ff0_0000_0000_0000;
    let bits = x.to_bits();
    if bits & EXPONENT == 0 {
        // Subnormal: the highest bit that is set.
        f64::from_bits(1 << (63 - bits.leading_zeros()))
    } else {
        f64::from_bits(bits & EXPONENT)
    }
}

fn largest(a: [f64; 3]) -> f64 {
    a.iter().fold(0.0, |a, b| kepler_math::f64::max(a, b.abs()))
}

fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length_squared(a: [f64; 3]) -> f64 {
    dot(a, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_power_of_two_is_at_most_the_number() {
        let tiny = f64::from_bits(1);
        assert_eq!(power_of_two_at_most(13.0), 8.0);
        assert_eq!(power_of_two_at_most(8.0), 8.0);
        assert_eq!(power_of_two_at_most(0.75), 0.5);
        assert_eq!(
            power_of_two_at_most(f64::MAX),
            f64::from_bits(0x7fe0_0000_0000_0000)
        );
        assert_eq!(power_of_two_at_most(f64::MIN_POSITIVE), f64::MIN_POSITIVE);
        assert_eq!(power_of_two_at_most(tiny), tiny, "the smallest subnormal");
        assert_eq!(power_of_two_at_most(13.0 * tiny), 8.0 * tiny);
    }
}
