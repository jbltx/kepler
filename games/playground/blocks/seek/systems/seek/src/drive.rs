//! Moves each driven body with the actions of its player, along the ground.

use kepler_sdk::math::{clamp, sqrt};
use kepler_sdk::{Access, System, Tick};

pub struct Drive;

impl System for Drive {
    const READS: &'static [Access] = &[];
    const WRITES: &'static [Access] = &[];

    fn run(tick: &mut Tick) {
        let players = tick.players();
        for body in crate::bodies(tick) {
            let seat = tick.attribute(body, "Seat");
            // Seat n is the player who joined n-th. One that hasn't joined sends nothing yet.
            let Some(player) = (1..=players).find(|p| f64::from(*p) == seat) else {
                continue;
            };
            let player = player - 1;
            let speed = tick.attribute(body, "Speed");
            let x = clamp(tick.action(player, "MoveX"), -1.0, 1.0);
            let z = clamp(tick.action(player, "MoveZ"), -1.0, 1.0);
            // Both axes at once go no faster than one: the input is at most one long.
            let length = sqrt(x * x + z * z);
            let scale = if length > 1.0 { speed / length } else { speed };
            let (x, z) = (x * scale, z * scale);
            let [_, y, _] = tick.velocity(body);
            tick.set_velocity(body, [x, y, z]);
        }
    }
}
