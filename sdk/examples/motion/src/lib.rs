//! Two systems that any game could use: one moves anything with a velocity, and one counts down a
//! timer. When a timer ends, its entity goes and a new one comes, with a random velocity.

#![no_std]

use kepler_sdk::{Access, System, Tick, component, resource};

/// `[x, y]`.
const POSITION: &str = "motion.position";
/// `[x, y]`, per second.
const VELOCITY: &str = "motion.velocity";
/// `[seconds]`.
const STEP: &str = "time.step";
/// `[seconds left]`.
const TIMER: &str = "countdown.timer";

struct Move;

impl System for Move {
    const READS: &'static [Access] = &[component(VELOCITY), resource(STEP)];
    const WRITES: &'static [Access] = &[component(POSITION)];

    fn run(tick: &mut Tick) {
        let step = tick.resource(STEP)[0];
        // Each player pushes everything along x with the action `push`.
        let mut push = 0.0;
        for player in 0..tick.players() {
            push += tick.action(player, "push");
        }
        for entity in tick.query(&[POSITION, VELOCITY]) {
            let (Some(at), Some(velocity)) =
                (tick.get(POSITION, entity), tick.get(VELOCITY, entity))
            else {
                continue;
            };
            let x = at[0] + (velocity[0] + push) * step;
            let y = at[1] + velocity[1] * step;
            tick.set(POSITION, entity, &[x, y]);
        }
    }
}

struct Countdown;

impl System for Countdown {
    const READS: &'static [Access] = &[resource(STEP)];
    const WRITES: &'static [Access] = &[component(TIMER), component(POSITION), component(VELOCITY)];

    fn run(tick: &mut Tick) {
        let step = tick.resource(STEP)[0];
        for entity in tick.entities(TIMER) {
            let Some(timer) = tick.get(TIMER, entity) else {
                continue;
            };
            let left = timer[0] - step;
            if left > 0.0 {
                tick.set(TIMER, entity, &[left]);
                continue;
            }
            tick.despawn(entity);
            let next = tick.spawn();
            let velocity = [tick.random() * 2.0 - 1.0, tick.random() * 2.0 - 1.0];
            let seconds = f64::from(tick.random_int(1, 5));
            tick.set(POSITION, next, &[0.0, 0.0]);
            tick.set(VELOCITY, next, &velocity);
            tick.set(TIMER, next, &[seconds]);
        }
    }
}

kepler_sdk::script! {
    system "Move" = Move;
    system "Countdown" = Countdown;
}
