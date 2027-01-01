//! Moves each seeker toward the nearest driven body, and counts each one that reaches it.

use kepler_sdk::math::sqrt;
use kepler_sdk::prelude::Vec;
use kepler_sdk::{Access, Pose, System, Tick, resource};

/// How many times a seeker reached a driven body: `[count]`.
const CAUGHT: &str = "seek_caught";
/// How near, along the ground, counts as reached, in metres.
const REACH: f64 = 1.5;
/// How far from the body it reached a seeker goes back, in metres.
const BACK: f64 = 10.0;
/// Applied to a seeker each time it reaches a driven body. Its cue is for the sounds.
const CAUGHT_EFFECT: &str = "SeekCaughtEffect";

pub struct Seek;

impl System for Seek {
    const READS: &'static [Access] = &[];
    const WRITES: &'static [Access] = &[resource(CAUGHT)];

    fn run(tick: &mut Tick) {
        let bodies = crate::bodies(tick);
        let driven: Vec<[f64; 3]> = bodies
            .iter()
            .filter(|b| tick.attribute(**b, "Seat") > 0.0)
            .map(|b| tick.pose(*b).position)
            .collect();
        let mut caught = tick.resource(CAUGHT).first().copied().unwrap_or(0.0);
        for body in bodies {
            if tick.attribute(body, "Seeks") <= 0.0 {
                continue;
            }
            let pose = tick.pose(body);
            let [x, y, z] = pose.position;
            // The nearest along the ground, the first of the lowest entities if two are as near.
            let mut nearest: Option<(f64, f64, f64)> = None;
            for [tx, _, tz] in &driven {
                let (dx, dz) = (tx - x, tz - z);
                let distance = sqrt(dx * dx + dz * dz);
                if nearest.is_none_or(|(d, _, _)| distance < d) {
                    nearest = Some((distance, dx, dz));
                }
            }
            let [_, up, _] = tick.velocity(body);
            let Some((distance, dx, dz)) = nearest else {
                tick.set_velocity(body, [0.0, up, 0.0]);
                continue;
            };
            if distance < REACH {
                caught += 1.0;
                tick.apply_effect(body, CAUGHT_EFFECT);
                // Straight back, away from it. On top of it, back along X.
                let (ax, az) = if distance > 0.0 {
                    (dx / distance, dz / distance)
                } else {
                    (1.0, 0.0)
                };
                let position = [x + dx - ax * BACK, y, z + dz - az * BACK];
                tick.set_pose(body, Pose { position, ..pose });
                tick.set_velocity(body, [0.0, up, 0.0]);
                continue;
            }
            let speed = tick.attribute(body, "Speed") / distance;
            tick.set_velocity(body, [dx * speed, up, dz * speed]);
        }
        tick.set_resource(CAUGHT, &[caught]);
    }
}
