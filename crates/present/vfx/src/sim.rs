//! The simulation on the CPU: the reference for the shaders, and the run that the targets measure.
//! The shaders do the same steps in the same order, from the same random numbers.

use crate::expr::Inputs;
use crate::{Effect, Error, Modifier, Position, Velocity};
use bytemuck::{Pod, Zeroable};
use kepler_math::{Vec3, f32 as m};

/// Seconds of one step. Effects step at a fixed rate, so the same seed gives the same particles
/// at any frame rate.
pub const STEP: f32 = 1.0 / 60.0;

/// One particle, as the graphics card stores it: 64 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Particle {
    pub position: [f32; 3],
    pub age: f32,
    pub velocity: [f32; 3],
    pub life: f32,
    /// Linear light and alpha.
    pub color: [f32; 4],
    pub size: f32,
    pub alive: u32,
    pub pad: [u32; 2],
}

impl Particle {
    #[must_use]
    pub fn position(&self) -> Vec3 {
        Vec3::new(self.position[0], self.position[1], self.position[2])
    }

    #[must_use]
    pub fn velocity(&self) -> Vec3 {
        Vec3::new(self.velocity[0], self.velocity[1], self.velocity[2])
    }

    fn inputs(&self, time: f32) -> Inputs {
        Inputs {
            age: self.age,
            life: self.life,
            time,
            size: self.size,
            speed: self.velocity().length(),
        }
    }
}

/// PCG's hash of one number (Jarzynski and Olano, 2020). The shaders have the same.
#[must_use]
pub fn hash(x: u32) -> u32 {
    let state = x.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

/// A number from 0 to below 1 for the call `slot` of `random` of the particle `index`.
#[must_use]
#[allow(clippy::cast_precision_loss)] // 24 bits fit.
pub fn random(seed: u32, index: u32, slot: u32) -> f32 {
    let h = hash(seed ^ hash(index ^ hash(slot)));
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// How many particles start in step `step`: the bursts in its time, and the rate's.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // At least 0.
#[allow(clippy::cast_precision_loss)] // Steps of a run.
pub fn due(effect: &Effect, step: u32) -> u32 {
    let (from, to) = (step as f32 * STEP, (step + 1) as f32 * STEP);
    let spawn = &effect.spawn;
    let mut count: u32 = spawn
        .bursts
        .iter()
        .filter(|(at, _)| *at >= from && *at < to)
        .map(|(_, n)| *n)
        .fold(0, u32::saturating_add);
    let made = |t: f32| m::floor(spawn.rate * m::min(t, spawn.duration)) as u32;
    count = count.saturating_add(made(to) - made(from));
    count
}

/// Rotates `local`, about +Y, so that +Y becomes `axis`.
fn turn(local: Vec3, axis: Vec3) -> Vec3 {
    let (t, b) = basis(axis);
    t * local.x + axis * local.y + b * local.z
}

/// Two directions at right angles to `axis` and each other.
pub(crate) fn basis(axis: Vec3) -> (Vec3, Vec3) {
    let other = if axis.y.abs() < 0.99 {
        Vec3::Y
    } else {
        Vec3::X
    };
    let t = other.cross(axis).normalized().unwrap_or(Vec3::X);
    (t, axis.cross(t))
}

/// A direction from two random numbers, within `angle` of +Y.
fn in_cone(u: f32, v: f32, angle: f32) -> Vec3 {
    let y = 1.0 + (m::cos(angle) - 1.0) * u;
    let r = m::sqrt(m::max(0.0, 1.0 - y * y));
    let (s, c) = m::sin_cos(v * std::f32::consts::TAU);
    Vec3::new(r * c, y, r * s)
}

/// A new particle, `index` of all that the effect spawned, at `time`.
///
/// # Errors
/// If a field of `init` gives a number that isn't finite.
pub fn init(effect: &Effect, index: u32, time: f32) -> Result<Particle, Error> {
    let mut rand = |slot: u32| random(effect.seed, index, slot);
    let shapes = effect.shape_slots();
    let none = Inputs {
        time,
        ..Inputs::default()
    };
    let init = &effect.init;
    let position = match init.position {
        Position::Point { at } => at,
        Position::Sphere {
            at,
            radius,
            surface,
        } => {
            let way = in_cone(rand(shapes), rand(shapes + 1), std::f32::consts::PI);
            let r = if surface {
                radius
            } else {
                radius * m::cbrt(rand(shapes + 2))
            };
            at + way * r
        }
        Position::Box { at, half } => {
            let s = [0, 1, 2].map(|i| rand(shapes + i) * 2.0 - 1.0);
            at + Vec3::new(half.x * s[0], half.y * s[1], half.z * s[2])
        }
    };
    let velocity = match &init.velocity {
        Velocity::Cone { axis, angle, speed } => {
            let way = in_cone(rand(shapes + 3), rand(shapes + 4), *angle);
            turn(way, *axis) * speed.eval(&none, &mut rand)
        }
        Velocity::Sphere { speed } => {
            let way = in_cone(rand(shapes + 3), rand(shapes + 4), std::f32::consts::PI);
            way * speed.eval(&none, &mut rand)
        }
        Velocity::Vector(e) => {
            let [x, y, z] = [0, 1, 2].map(|i| e[i].eval(&none, &mut rand));
            Vec3::new(x, y, z)
        }
    };
    let life = init.life.eval(&none, &mut rand);
    let size = init.size.eval(&none, &mut rand);
    let checks = [
        ("init.velocity", velocity.is_finite()),
        ("init.life", life.is_finite()),
        ("init.size", size.is_finite()),
    ];
    for (field, ok) in checks {
        if !ok {
            return Err(Error::new(
                field,
                format!("particle {index} got a number that isn't finite"),
                "keep away from a square root or a power of a negative number, and from dividing by 0",
            ));
        }
    }
    Ok(Particle {
        position: [position.x, position.y, position.z],
        age: 0.0,
        velocity: [velocity.x, velocity.y, velocity.z],
        life,
        color: init.color,
        size,
        alive: 1,
        pad: [0; 2],
    })
}

/// One step of one living particle: older, the forces, then it moves and collides. Gives whether
/// it still lives.
///
/// # Errors
/// If a modifier gives a speed that isn't finite.
pub fn update(effect: &Effect, p: &mut Particle, time: f32) -> Result<bool, Error> {
    p.age += STEP;
    if p.age >= p.life {
        p.alive = 0;
        return Ok(false);
    }
    let mut v = p.velocity();
    let mut no_random = |_| 0.0;
    for (i, modifier) in effect.update.iter().enumerate() {
        let inputs = Particle {
            velocity: [v.x, v.y, v.z],
            ..*p
        }
        .inputs(time);
        let mut eval = |e: &crate::expr::Expr| e.eval(&inputs, &mut no_random);
        match modifier {
            Modifier::Gravity(g) => v += *g * STEP,
            Modifier::Drag(amount) => v = v * m::max(0.0, 1.0 - eval(amount) * STEP),
            Modifier::Attractor { at, strength } => {
                let d = *at - p.position();
                let length = d.length();
                if length > 1e-4 {
                    v += d * (eval(strength) * STEP / length);
                }
            }
            Modifier::Accelerate(e) => {
                v += Vec3::new(eval(&e[0]), eval(&e[1]), eval(&e[2])) * STEP;
            }
            Modifier::Floor { .. } => {}
        }
        if !v.is_finite() {
            return Err(Error::new(
                &format!("update[{i}]"),
                "it gave a speed that isn't finite",
                "keep away from dividing by 0 and from huge numbers",
            ));
        }
    }
    let mut at = p.position() + v * STEP;
    for modifier in &effect.update {
        if let Modifier::Floor { height, bounce } = *modifier
            && at.y < height
        {
            at.y = height;
            v.y = -v.y * bounce;
        }
    }
    p.position = [at.x, at.y, at.z];
    p.velocity = [v.x, v.y, v.z];
    Ok(true)
}

/// A seeded run of an effect on the CPU, step by step, with the same free list as the shaders.
pub struct Run<'a> {
    effect: &'a Effect,
    particles: Vec<Particle>,
    /// Free places, taken from the end.
    free: Vec<u32>,
    step: u32,
    /// How many particles the effect asked for so far, and the index of the next one.
    spawned: u32,
    /// Those that didn't fit.
    dropped: u32,
}

impl<'a> Run<'a> {
    #[must_use]
    pub fn new(effect: &'a Effect) -> Self {
        Self {
            effect,
            particles: vec![Particle::default(); effect.capacity as usize],
            free: (0..effect.capacity).rev().collect(),
            step: 0,
            spawned: 0,
            dropped: 0,
        }
    }

    /// Seconds since the start.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // Steps of a run.
    pub fn time(&self) -> f32 {
        self.step as f32 * STEP
    }

    /// The living particles.
    pub fn alive(&self) -> impl Iterator<Item = &Particle> {
        self.particles.iter().filter(|p| p.alive != 0)
    }

    /// Every place, living or not, in the order of the graphics card's buffer.
    #[must_use]
    pub fn particles(&self) -> &[Particle] {
        &self.particles
    }

    #[must_use]
    pub fn dropped(&self) -> u32 {
        self.dropped
    }

    /// Whether nothing lives and nothing will spawn.
    #[must_use]
    pub fn is_over(&self) -> bool {
        let spawn = &self.effect.spawn;
        let last = spawn.bursts.iter().map(|(at, _)| *at).fold(
            if spawn.rate > 0.0 {
                spawn.duration
            } else {
                0.0
            },
            m::max,
        );
        self.time() > last && self.free.len() == self.particles.len()
    }

    /// One step: the living age and move, then the new ones start.
    ///
    /// # Errors
    /// If an expression gives a number that isn't finite.
    pub fn step(&mut self) -> Result<(), Error> {
        let time = self.time();
        for (i, p) in self.particles.iter_mut().enumerate() {
            if p.alive != 0 && !update(self.effect, p, time)? {
                #[allow(clippy::cast_possible_truncation)] // Below the capacity.
                self.free.push(i as u32);
            }
        }
        for _ in 0..due(self.effect, self.step) {
            let index = self.spawned;
            self.spawned = self.spawned.wrapping_add(1);
            let Some(slot) = self.free.pop() else {
                self.dropped += 1;
                continue;
            };
            self.particles[slot as usize] = init(self.effect, index, time)?;
        }
        self.step += 1;
        Ok(())
    }
}
