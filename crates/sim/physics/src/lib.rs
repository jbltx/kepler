//! Rigid bodies, joints and characters, on Jolt.
//!
//! [`Physics`] is a [`Part`](kepler_ecs::Part) of the world, so snapshots and state hashes hold all
//! of it: poses, sleep, and the contact and joint forces Jolt starts the next tick from. A restore
//! works at any tick, across bodies created or removed since, and in another process.
//!
//! We use the raw layer `oxijolt-sys`, because the safe `oxijolt` refuses the last two. Jolt's own
//! recipe is to make the set of objects match first and then read its state stream. For that we keep
//! every description, own all ids, and mirror the order of Jolt's constraint list.
//! See `docs/decisions/0001-physics.md`.
//!
//! [`Physics::cast_ray`], [`Physics::cast_shape`] and [`Physics::overlap`] ask what is where.
//! [`Physics::set_transform`], [`Physics::set_velocity`] and [`Physics::set_angular_velocity`] move
//! a body from outside.

mod desc;
mod jolt;
pub mod limits;

pub use desc::{Body, Ground, Heights, Joint, JointId, Motion, Shape};
pub use jolt::{Hit, Physics, QueryError, SetError};

/// The fixed step, in seconds.
pub const TICK: f32 = 1.0 / 60.0;
