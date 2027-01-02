//! Walks each unit by what its player sends: `WalkForward` and `WalkRight`, at the unit's
//! `WalkSpeed`. The player is the one in its `walk_driver`, or without one, the player who controls
//! it. It sets the body's velocity along the ground each tick, and keeps how fast the body falls.
//! Nothing sent stops the unit.

use kepler_sdk::alloc::collections::BTreeMap;
use kepler_sdk::math;
use kepler_sdk::{Access, Entity, System, Tick, component};

/// `[player]`: who walks the unit, from 0 in the order the players joined, instead of the player
/// who controls it. Only read.
const DRIVER: &str = "walk_driver";
/// `[x, z]`: the way ahead on the ground, of any length. Without it, or at length 0, [`AHEAD`].
/// Only read.
const FACING: &str = "walk_facing";

const FORWARD: &str = "WalkForward";
const RIGHT: &str = "WalkRight";
/// The attribute that says how fast the unit walks, in metres per second. A project that names it
/// otherwise changes it here, in its own copy of the block.
const SPEED: &str = "WalkSpeed";

/// The fastest walk, in metres per second: the fastest velocity that a system may set.
const FASTEST: f64 = 500.0;
/// The fastest velocity that the walk sets, fall included. Physics checks the speed in `f32`,
/// whose rounding may add a few parts in ten million: this stays clear of them.
const FASTEST_SET: f64 = FASTEST * (1.0 - 1e-6);

/// Ahead without a `walk_facing`: along -Z, so that the right is along +X.
const AHEAD: [f64; 2] = [0.0, -1.0];

pub struct Walk;

impl System for Walk {
    const READS: &'static [Access] = &[component(DRIVER), component(FACING)];
    const WRITES: &'static [Access] = &[];

    fn run(tick: &mut Tick) {
        for (unit, player) in walkers(tick) {
            let forward = axis(tick.action(player, FORWARD));
            let right = axis(tick.action(player, RIGHT));
            // Both at once walk no faster than one.
            let length = math::sqrt(forward * forward + right * right);
            let scale = if length > 1.0 { 1.0 / length } else { 1.0 };
            let speed = speed(tick, unit) * scale;
            let [ax, az] = ahead(tick, unit);
            // The right of ahead, with Y up: the cross product of ahead and up.
            let (rx, rz) = (-az, ax);
            let x = (forward * ax + right * rx) * speed;
            let z = (forward * az + right * rz) * speed;
            let [_, y, _] = tick.velocity(unit);
            // Physics refuses a velocity above its limit, fall included: the fall keeps its
            // speed, and the walk gets what is left.
            let [x, z] = within(x, z, FASTEST_SET * FASTEST_SET - y * y);
            tick.set_velocity(unit, [x, y, z]);
        }
    }
}

/// `[x, z]`, shortened to a square length of at most `most`.
fn within(x: f64, z: f64, most: f64) -> [f64; 2] {
    let length = x * x + z * z;
    if length <= most {
        [x, z]
    } else if most > 0.0 {
        let scale = math::sqrt(most / length);
        [x * scale, z * scale]
    } else {
        [0.0, 0.0]
    }
}

/// Each unit that a player walks, with that player, the lowest unit first: the one in its
/// `walk_driver`, or without one, the player who controls it, if it has the attribute [`SPEED`]. A
/// player who sends no actions walks nothing.
fn walkers(tick: &Tick) -> BTreeMap<Entity, u32> {
    let mut walkers: BTreeMap<Entity, u32> = (tick.controlled().into_iter())
        .filter(|(unit, _)| tick.has_attribute(*unit, SPEED))
        .collect();
    for unit in tick.entities(DRIVER) {
        match driver(tick, unit) {
            Some(player) => walkers.insert(unit, player),
            None => walkers.remove(&unit),
        };
    }
    walkers.retain(|_, player| *player < tick.players());
    walkers
}

/// The player in the `walk_driver` of `unit`, if it is a whole number.
fn driver(tick: &Tick, unit: Entity) -> Option<u32> {
    let value = *tick.get(DRIVER, unit)?.first()?;
    let player = value as u32;
    (f64::from(player) == value).then_some(player)
}

/// An action as a way along one axis, from -1 to 1.
fn axis(value: f64) -> f64 {
    if value.is_finite() {
        math::clamp(value, -1.0, 1.0)
    } else {
        0.0
    }
}

/// How fast the unit walks: its attribute, from 0 to [`FASTEST`].
fn speed(tick: &Tick, unit: Entity) -> f64 {
    let speed = tick.attribute(unit, SPEED);
    if speed.is_finite() {
        math::clamp(speed, 0.0, FASTEST)
    } else {
        0.0
    }
}

/// The way ahead of `unit`, of length one.
fn ahead(tick: &Tick, unit: Entity) -> [f64; 2] {
    let facing = tick.get(FACING, unit).unwrap_or_default();
    let [x, z] = facing[..] else {
        return AHEAD;
    };
    let length = math::sqrt(x * x + z * z);
    if length.is_finite() && length > 0.0 {
        [x / length, z / length]
    } else {
        AHEAD
    }
}
