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

/// Whether a way is at most `range` long. The floats decide unless the two are too close to call.
fn is_within(way: [f64; 3], range: f64) -> bool {
    roughly_within(way, range).unwrap_or_else(|| exactly_within(way, range))
}

/// Whether a way is at most `range` long, or `None` when rounding could change the answer. Scaled
/// near the larger of the two, so that no square overflows or underflows.
fn roughly_within(way: [f64; 3], range: f64) -> Option<bool> {
    let larger = kepler_math::f64::max(largest(way), range);
    if larger == 0.0 {
        return Some(true);
    }
    // A way that overflowed is longer than any finite range.
    if !larger.is_finite() {
        return Some(false);
    }
    // A power of two divides without rounding, apart from bits below the smallest number.
    let scale = power_of_two_at_most(larger);
    let scaled = range / scale;
    let squared = length_squared(way.map(|v| v / scale));
    let range_squared = scaled * scaled;
    // The squares and their sum round by a few epsilons at most. One side is at least 1, so bits
    // that underflow, worth less than 2^-2000, are far smaller still.
    if squared < range_squared * (1.0 - CLOSE) {
        Some(true)
    } else if squared > range_squared * (1.0 + CLOSE) {
        Some(false)
    } else {
        None
    }
}

/// The relative band in which rounding may decide a range check: 16 roundings and more.
const CLOSE: f64 = 16.0 * f64::EPSILON;

/// The squares of finite numbers, added without rounding: one bit for each power of two from
/// 2^-2148 (the square of the smallest number) up to above the square of the largest.
const LIMBS: usize = 68;

/// Whether the sum of the squares of `way` is at most the square of `range`, without rounding.
fn exactly_within(way: [f64; 3], range: f64) -> bool {
    let mut sum = [0u64; LIMBS];
    for v in way {
        add_square(&mut sum, v);
    }
    let mut bound = [0u64; LIMBS];
    add_square(&mut bound, range);
    // The highest limb that differs decides.
    sum.iter().rev().cmp(bound.iter().rev()) != core::cmp::Ordering::Greater
}

/// Adds the exact square of a finite `x` to `sum`, whose lowest bit is 2^-2148.
fn add_square(sum: &mut [u64; LIMBS], x: f64) {
    let bits = x.to_bits() & !(1 << 63);
    let exponent = (bits >> 52) as u32;
    let fraction = bits & ((1 << 52) - 1);
    // x is mantissa * 2^(shift - 1074), so its square is mantissa^2 * 2^(2 shift - 2148).
    let (mantissa, shift) = if exponent == 0 {
        (fraction, 0)
    } else {
        (fraction + (1 << 52), exponent - 1)
    };
    let square = u128::from(mantissa) * u128::from(mantissa);
    let at = 2 * shift as usize;
    let (limb, offset) = (at / 64, at % 64);
    // 106 bits of square, moved up by less than 64, fill three limbs at most.
    // The bits that leave the top of `low` come back in `high`.
    let low = square << offset;
    let high = if offset == 0 {
        0
    } else {
        square >> (128 - offset)
    };
    let words = [low as u64, (low >> 64) as u64, high as u64];
    let mut carry = 0u64;
    for (i, word) in words.into_iter().enumerate() {
        let (a, c1) = sum[limb + i].overflowing_add(word);
        let (b, c2) = a.overflowing_add(carry);
        sum[limb + i] = b;
        carry = u64::from(c1) + u64::from(c2);
    }
    let mut i = limb + words.len();
    while carry != 0 {
        let (a, c) = sum[i].overflowing_add(carry);
        sum[i] = a;
        carry = u64::from(c);
        i += 1;
    }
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

    #[test]
    fn a_range_check_settles_the_boundary_exactly() {
        // 8589096156^2 + 7512400000^2 = 11410903844^2, but the floats round above it.
        let edge = 11_410_903_844.0;
        assert!(is_within([8_589_096_156.0, 7_512_400_000.0, 0.0], edge));
        assert!(!is_within([8_589_096_156.0, 7_512_400_001.0, 0.0], edge));
        // 1 + 1e-18 rounds to 1, yet the way is longer.
        assert!(!is_within([1.0, 1e-9, 0.0], 1.0));
        assert!(!is_within([1e300, 1e-300, 0.0], 1e300));
        assert!(is_within([-3.0, 0.0, -4.0], 5.0));
        assert!(!is_within([3.0, 4.0, 1e-300], 5.0));
    }

    #[test]
    fn exact_squares_reach_both_ends_of_the_numbers() {
        let tiny = f64::from_bits(1);
        assert!(!exactly_within([f64::MAX, f64::MAX, f64::MAX], f64::MAX));
        assert!(exactly_within([f64::MAX, 0.0, 0.0], f64::MAX));
        assert!(!exactly_within([f64::MAX, 0.0, tiny], f64::MAX));
        assert!(exactly_within([3.0 * tiny, 4.0 * tiny, 0.0], 5.0 * tiny));
        assert!(!exactly_within([3.0 * tiny, 4.0 * tiny, tiny], 5.0 * tiny));
        assert!(exactly_within([0.0; 3], 0.0));
        assert!(!exactly_within([tiny, 0.0, 0.0], 0.0));
        // Carries run across limbs: 2^-1022 is 2^52 times the smallest number.
        let normal = f64::MIN_POSITIVE;
        assert!(exactly_within([normal, normal, 0.0], normal * 1.5));
        assert!(!exactly_within([normal, normal, normal], normal * 1.5));
        // 3 is below the normal numbers here, 4 and 5 are not.
        let s = normal / 4.0;
        assert!(exactly_within([3.0 * s, 4.0 * s, 0.0], 5.0 * s));
        assert!(!exactly_within([3.0 * s, 4.0 * s, tiny], 5.0 * s));
    }

    #[test]
    fn the_floats_decide_only_far_from_the_boundary() {
        assert_eq!(roughly_within([1.0, 0.0, 0.0], 2.0), Some(true));
        assert_eq!(roughly_within([2.0, 0.0, 0.0], 1.0), Some(false));
        assert_eq!(roughly_within([0.0; 3], 0.0), Some(true));
        assert_eq!(roughly_within([f64::INFINITY, 0.0, 0.0], 1.0), Some(false));
        assert_eq!(roughly_within([3.0, 4.0, 0.0], 5.0), None);
        // Their squares round to 1 - 2^-48 and 1 + 2^-48, the ends of the band.
        let below = 1.0 - 8.0 * f64::EPSILON;
        let above = 1.0 + 8.0 * f64::EPSILON;
        assert_eq!(roughly_within([below, 0.0, 0.0], 1.0), None);
        assert_eq!(roughly_within([above, 0.0, 0.0], 1.0), None);
        assert!(is_within([below, 0.0, 0.0], 1.0));
        assert!(!is_within([above, 0.0, 0.0], 1.0));
    }

    /// (2^53 - 1)^2 has 52 ones in a row. Adding 2^54 to it carries past the limbs of the 2^54.
    #[test]
    fn a_carry_runs_as_far_as_it_must() {
        let two_to = |e: u64| f64::from_bits((1023 + e) << 52);
        let ones = 9_007_199_254_740_991.0 * two_to(38);
        let carry = two_to(65);
        let range = two_to(91);
        assert!(exactly_within([ones, 0.0, 0.0], range));
        assert!(!exactly_within([ones, carry, 0.0], range));
        assert!(!exactly_within([carry, ones, 0.0], range));
    }

    /// A carry that leaves the three words of a square keeps climbing while limbs overflow.
    #[test]
    fn a_carry_climbs_through_full_limbs() {
        let mut sum = [0u64; LIMBS];
        sum[..5].fill(u64::MAX);
        // The smallest number squares to the lowest bit.
        add_square(&mut sum, f64::from_bits(1));
        let mut expected = [0u64; LIMBS];
        expected[5] = 1;
        assert_eq!(sum, expected);
    }
}
