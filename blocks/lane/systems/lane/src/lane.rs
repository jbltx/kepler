//! Keeps each unit with a `lane_line` on that line, between its two ends, turned to one of them.
//! On the ground, the player who controls the unit walks it along the line with `LaneWalk` and
//! jumps with `LaneJump`, at its `LaneSpeed` and to its `LaneJumpHeight`. It faces the one in its
//! `lane_face`. Tags of the game keep it turned, still, or leave its velocity to others.

use kepler_sdk::{Access, Entity, Pose, System, Tick, component, math};

/// `[x1, z1, x2, z2]`: the two ends of the unit's line on the ground. Only read.
const LINE: &str = "lane_line";
/// `[entity]`: the one the unit faces. Only read.
const FACE: &str = "lane_face";
/// `[1]` if the unit faces the second end of its line, `[-1]` if the first. The block's, and the
/// game may write the first one.
const FACING: &str = "lane_facing";

const WALK: &str = "LaneWalk";
const JUMP: &str = "LaneJump";
/// How fast the unit walks, in metres per second.
const SPEED: &str = "LaneSpeed";
/// How high the unit jumps, in metres.
const HEIGHT: &str = "LaneJumpHeight";

// The settings of the game: tags that it has, by their names. A project without the moves block
// writes its own tags here, in its own copy of the block, or none. Each name must be a tag of
// the game.

/// A unit with one of these is left to others: no walk, no jump, and its velocity along the line
/// stays, such as the push of a hit.
const LEFT: &[&str] = &["MoveStop"];
/// A unit with one of these doesn't walk or jump: on the ground it stops.
const STILL: &[&str] = &["Move"];
/// A unit with one of these keeps the way it faces.
const TURNED: &[&str] = &["Move", "MoveStop"];

/// Gravity, in metres per second squared: that of the engine's physics.
const GRAVITY: f64 = 9.81;
/// The fastest velocity that the block sets: physics refuses one above 500 m/s, checked in `f32`,
/// whose rounding may add a few parts in ten million.
const FASTEST: f64 = 500.0 * (1.0 - 1e-6);
/// The highest jump, in metres: much more than any game needs, well below the fastest velocity.
const HIGHEST: f64 = 1000.0;
/// The lowest jump, in metres. A lower one would slow down while the unit still counts as on the
/// ground, see [`GAP`] and [`RISING`], and a held key would jump again and again in the air.
const LOWEST: f64 = 0.1;
/// How far down the block looks for the ground, in metres.
const PROBE: f64 = 100.0;
/// A unit whose lowest point is at most this far above the ground stands on it, in metres.
const GAP: f64 = 0.05;
/// A unit that rises faster than this, in metres per second, is in the air.
const RISING: f64 = 0.5;
/// Nearer than this, in metres, a hit is inside the unit, and the way to it has no direction.
const NEAR: f64 = 0.001;
/// Ticks in a second: physics steps by one of them.
const TICKS: f64 = 60.0;
/// The shortest line, in metres.
const SHORTEST: f64 = 0.001;

pub struct Lane;

impl System for Lane {
    const READS: &'static [Access] = &[component(LINE), component(FACE)];
    const WRITES: &'static [Access] = &[component(FACING)];

    fn run(tick: &mut Tick) {
        for unit in tick.entities(LINE) {
            step(tick, unit);
        }
    }
}

/// One line: where it starts on the ground, its way of length one and its length.
struct Line {
    start: [f64; 2],
    way: [f64; 2],
    length: f64,
}

fn step(tick: &mut Tick, unit: Entity) {
    let line = line(tick, unit);
    let pose = tick.pose(unit);
    let [x, y, z] = pose.position;
    // Where the unit is along the line, between its ends.
    let along = (x - line.start[0]) * line.way[0] + (z - line.start[1]) * line.way[1];
    let along = math::clamp(along, 0.0, line.length);

    let facing = facing(tick, unit, &line, along);
    tick.set(FACING, unit, &[facing]);

    let [vx, vy, vz] = tick.velocity(unit);
    let mut speed = vx * line.way[0] + vz * line.way[1];
    let mut rise = vy;
    let left = any(tick, unit, LEFT);
    let ground = if left {
        None
    } else {
        above_ground(tick, unit, pose.position, vy)
    };
    if let Some(above) = ground {
        if any(tick, unit, STILL) {
            speed = 0.0;
        } else if let Some(player) = tick.player_of(unit).filter(|p| *p < tick.players()) {
            speed = axis(tick.action(player, WALK)) * attribute(tick, unit, SPEED, FASTEST);
            let height = attribute(tick, unit, HEIGHT, HIGHEST);
            if tick.action(player, JUMP) != 0.0 && height >= LOWEST {
                // The height counts from the ground, also for a unit that is about to land.
                rise = math::sqrt(2.0 * GRAVITY * (height - above));
            }
        }
    }
    // Not out past an end in this tick's step.
    let speed = math::clamp(speed, -along * TICKS, (line.length - along) * TICKS);
    // Physics refuses a velocity above its limit: the rise keeps its speed, and the walk gets
    // what is left.
    let rise = math::clamp(rise, -FASTEST, FASTEST);
    let most = math::sqrt(math::max(FASTEST * FASTEST - rise * rise, 0.0));
    let speed = math::clamp(speed, -most, most);

    let [sx, sz] = line.start;
    let [wx, wz] = line.way;
    let position = [sx + wx * along, y, sz + wz * along];
    let rotation = turned_to([wx * facing, wz * facing]);
    tick.set_pose(unit, Pose { position, rotation });
    tick.set_velocity(unit, [wx * speed, rise, wz * speed]);
    // Upright: it turns only as the block turns it.
    tick.set_angular_velocity(unit, [0.0; 3]);
}

/// The line of the unit, as its `lane_line` says.
fn line(tick: &Tick, unit: Entity) -> Line {
    let numbers = tick.get(LINE, unit).unwrap_or_default();
    let [x1, z1, x2, z2] = numbers[..] else {
        panic!(
            "lane: `{LINE}` of entity {unit} holds {} numbers: give 4, [x1, z1, x2, z2], the two \
             ends of its line on the ground, as blocks/lane/KB.md says",
            numbers.len()
        );
    };
    let (dx, dz) = (x2 - x1, z2 - z1);
    let length = math::sqrt(dx * dx + dz * dz);
    if !(length.is_finite() && length >= SHORTEST && x1.is_finite() && z1.is_finite()) {
        panic!(
            "lane: `{LINE}` of entity {unit} is {numbers:?}: give two ends at least 1 mm apart, \
             [x1, z1, x2, z2], as blocks/lane/KB.md says"
        );
    }
    Line {
        start: [x1, z1],
        way: [dx / length, dz / length],
        length,
    }
}

/// `1` if the unit faces the second end, `-1` if the first: toward the one in its `lane_face`,
/// unless a tag keeps it turned. Else as it was.
fn facing(tick: &Tick, unit: Entity, line: &Line, along: f64) -> f64 {
    let was = match tick.get(FACING, unit).unwrap_or_default().first() {
        Some(&value) if value < 0.0 => -1.0,
        _ => 1.0,
    };
    let Some(other) = face(tick, unit) else {
        return was;
    };
    if any(tick, unit, TURNED) {
        return was;
    }
    let [x, _, z] = tick.pose(other).position;
    let [sx, sz] = line.start;
    let theirs = (x - sx) * line.way[0] + (z - sz) * line.way[1];
    let ahead = theirs - along;
    if ahead > 0.0 {
        1.0
    } else if ahead < 0.0 {
        -1.0
    } else {
        was
    }
}

/// The one in the unit's `lane_face`, if it has one.
fn face(tick: &Tick, unit: Entity) -> Option<Entity> {
    let numbers = tick.get(FACE, unit)?;
    let other = match numbers[..] {
        [value] if whole(value) => value as Entity,
        _ => panic!(
            "lane: `{FACE}` of entity {unit} is {numbers:?}: give [entity], the number of the one \
             it faces, as blocks/lane/KB.md says"
        ),
    };
    (other != unit).then_some(other)
}

/// Whether `value` is a whole number of 0 or more that an `f64` holds exactly, as the number of
/// an entity.
fn whole(value: f64) -> bool {
    (0.0..9_007_199_254_740_992.0).contains(&value) && value == math::trunc(value)
}

/// How far above the ground the unit stands, if it does: its lowest point below its centre is at
/// most [`GAP`] above the nearest body under it, and it doesn't rise.
fn above_ground(tick: &Tick, unit: Entity, centre: [f64; 3], rise: f64) -> Option<f64> {
    if rise > RISING {
        return None;
    }
    let down = tick.cast_ray(centre, [0.0, -PROBE, 0.0]);
    // The ray starts inside the unit, which it always meets.
    let ground = down
        .iter()
        .find(|h| h.entity != unit && h.distance > NEAR)?;
    // Back up from the ground to the centre: the first point of the unit that it meets is its
    // lowest there.
    let up = tick.cast_ray(ground.point, [0.0, ground.distance, 0.0]);
    up.iter()
        .find(|h| h.entity == unit)
        .map(|h| math::max(h.distance, 0.0))
        .filter(|above| *above <= GAP)
}

/// Whether the unit has one of `tags`.
fn any(tick: &Tick, unit: Entity, tags: &[&str]) -> bool {
    tags.iter().any(|tag| tick.has_tag(unit, tag))
}

/// An action as a way along the line, from -1 to 1.
fn axis(value: f64) -> f64 {
    if value.is_finite() {
        math::clamp(value, -1.0, 1.0)
    } else {
        0.0
    }
}

/// An attribute of the unit, from 0 to `most`.
fn attribute(tick: &Tick, unit: Entity, name: &str, most: f64) -> f64 {
    let value = tick.attribute(unit, name);
    if value.is_finite() {
        math::clamp(value, 0.0, most)
    } else {
        0.0
    }
}

/// The turn about Y that takes ahead, +Z as a placement without a rotation faces, to `way`, of
/// length one along the ground. `[x, y, z, w]`.
fn turned_to(way: [f64; 2]) -> [f64; 4] {
    let [x, z] = way;
    // Half the angle from +Z: cos θ = z and sin θ = x.
    let w = math::sqrt(math::max((1.0 + z) / 2.0, 0.0));
    let y = math::sqrt(math::max((1.0 - z) / 2.0, 0.0));
    let y = if x < 0.0 { -y } else { y };
    let length = math::sqrt(w * w + y * y);
    [0.0, y / length, 0.0, w / length]
}
