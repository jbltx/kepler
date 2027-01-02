//! A system that any game could use: each body of an entity with the tag `Seeker` rolls toward the
//! nearest body with the tag `Sought` that it sees, along the ground. It asks the engine where
//! bodies are, what is near and what it sees, and sets their velocity: it declares no part of its
//! own.

#![no_std]

use kepler_sdk::{Access, Entity, System, Tick, math};

/// Who has it moves.
const SEEKER: &str = "Seeker";
/// Who has it is sought. Other bodies, such as a floor or a wall, only hide what is behind them.
const SOUGHT: &str = "Sought";
/// How far a seeker sees, in metres.
const SIGHT: f64 = 20.0;
/// How far from the origin the bodies are, in metres.
const WORLD: f64 = 1000.0;
/// How fast a seeker rolls along the ground, in metres per second.
const SPEED: f64 = 3.0;

struct Nearest;

impl System for Nearest {
    const READS: &'static [Access] = &[];
    const WRITES: &'static [Access] = &[];

    fn run(tick: &mut Tick) {
        for seeker in tick.overlap_sphere([0.0; 3], WORLD) {
            if !tick.has_tag(seeker, SEEKER) {
                continue;
            }
            let fall = tick.velocity(seeker)[1];
            let velocity = match nearest(tick, seeker) {
                Some([x, z]) => [x * SPEED, fall, z * SPEED],
                // It sees nobody, or stands right above or below whom it sees: it stops.
                None => [0.0, fall, 0.0],
            };
            tick.set_velocity(seeker, velocity);
        }
    }
}

/// The way along the ground, of length one, to the nearest other sought body that `seeker` sees. The
/// lowest entity wins between two at the same distance. `None` if it sees nobody, or if the nearest
/// is right above or below it.
fn nearest(tick: &Tick, seeker: Entity) -> Option<[f64; 2]> {
    let from = tick.pose(seeker).position;
    let mut best: Option<(f64, Option<[f64; 2]>)> = None;
    for other in tick.overlap_sphere(from, SIGHT) {
        if other == seeker || !tick.has_tag(other, SOUGHT) || !tick.sees(seeker, other) {
            continue;
        }
        let to = tick.pose(other).position;
        let [x, y, z] = [0, 1, 2].map(|i| to[i] - from[i]);
        let distance = math::sqrt(x * x + y * y + z * z);
        // The sphere also finds a body whose middle is outside it.
        if distance > SIGHT || best.is_some_and(|(nearest, _)| nearest <= distance) {
            continue;
        }
        let along = math::sqrt(x * x + z * z);
        let way = (along > 0.0).then(|| [x / along, z / along]);
        best = Some((distance, way));
    }
    best.and_then(|(_, way)| way)
}

kepler_sdk::script! {
    system "Nearest" = Nearest;
}
