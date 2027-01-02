//! The range of every kind of value that Jolt gets, so that finite input stays finite in there.
//!
//! Jolt works in `f32` and multiplies freely. Most limits are far from an overflow. The tight spot
//! is the solver, which goes wrong when a body turns much more easily than it moves. That sets
//! [`LARGEST_PROPORTION`] and [`LARGEST_LEVERAGE`]. The test `values_at_the_limits_stay_finite`
//! runs worlds made of the ends of these ranges.
//!
//! A call with a value out of range panics, and a snapshot with one is an error.

use crate::TICK;
use kepler_math::{Quat, Vec3};
use std::ops::RangeInclusive;

/// The most bodies and characters of one [`Physics`](crate::Physics).
pub const MOST_BODIES: usize = 16384;

/// Radius or half size of any shape, and the spacing of terrain, in metres.
pub const SMALLEST: f32 = 0.001;
/// Coordinates, terrain heights, and half the size of anything static, in metres.
pub const LARGEST: f32 = 100_000.0;
/// Radius or half size of a dynamic body, and how far from its centre a joint can hold it, in metres.
pub const LARGEST_MOVING: f32 = 100.0;
/// How many times longer than thin a dynamic body can be.
pub const LARGEST_PROPORTION: f32 = 1000.0;
/// How far out a joint can hold a dynamic body, for its size: the sum over its axes of
/// `mass * arm² / inertia`. A ball reaches it at 44 times its radius, a cube at 57 times half its
/// size, and a rod can be held at its ends.
pub const LARGEST_LEVERAGE: f32 = 10_000.0;
/// Each part of a velocity, in metres or radians per second. Jolt slows bodies to 500 m/s and 47
/// rad/s by itself. Characters fall no faster than this.
pub const FASTEST: f32 = 10_000.0;
/// The speed of a body, in metres per second: Jolt's own limit. Jolt slows a faster body to it,
/// so [`Physics::set_velocity`](crate::Physics::set_velocity) refuses one.
pub const FASTEST_BODY: f32 = 500.0;
/// The spin of a body, in radians per second: just under Jolt's own limit of a quarter turn per
/// step, 47.12. Jolt slows a faster body to it, so
/// [`Physics::set_angular_velocity`](crate::Physics::set_angular_velocity) refuses one.
pub const FASTEST_SPIN: f32 = 47.0;
/// Gravity up or down, in metres per second squared.
pub const STRONGEST_GRAVITY: f32 = 1000.0;
/// Friction and restitution, from zero.
pub const HIGHEST_SURFACE: f32 = 100.0;

/// The impulse of a joint, above which it doesn't carry over to the next step. Stopping the heaviest
/// body from 500 m/s takes less.
pub(crate) const LARGEST_IMPULSE: f32 = 1.0e13;

/// What falls for years gets further than [`LARGEST`]. But at [`FASTEST`], a step is too small to
/// change an `f32` beyond this. So only made up bytes have such a position.
const REACH: f32 = 1.0e10;
const _: () = assert!(FASTEST * TICK < REACH * f32::EPSILON / 4.0);

pub(crate) fn is_size(size: f32, largest: f32) -> bool {
    (SMALLEST..=largest).contains(&size)
}

pub(crate) fn is_surface(value: f32) -> bool {
    (0.0..=HIGHEST_SURFACE).contains(&value)
}

/// Whether each part of the vector is in range, on both sides of zero.
pub(crate) fn within(v: Vec3, limit: f32) -> bool {
    all_within(&[v.x, v.y, v.z], limit)
}

pub(crate) fn all_within(values: &[f32], limit: f32) -> bool {
    let range: RangeInclusive<f32> = -limit..=limit;
    values.iter().all(|v| range.contains(v))
}

/// For positions, and for what Jolt derives from them.
pub(crate) fn are_reachable(values: &[f32]) -> bool {
    all_within(values, REACH)
}

pub(crate) fn is_rotation(q: Quat) -> bool {
    let length = q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w;
    (length - 1.0).abs() <= 0.01
}

/// Characters stand upright and walk along X and Z, so gravity can't pull them sideways.
pub(crate) fn is_gravity(gravity: Vec3) -> bool {
    gravity.x == 0.0 && gravity.z == 0.0 && within(gravity, STRONGEST_GRAVITY)
}
