//! Where a sound comes from: a listener and the emitters it hears, how loud each is at its distance,
//! where it is in the stereo field and how much its pitch moves (Doppler).
//!
//! Only `+ - * /`, `sqrt` and the min, max and clamp of `kepler-math`, so native and wasm give the
//! same bits, as in [`dsp`](crate::dsp). No HRTF yet: behind sounds as in front.

use crate::Steer;
use kepler_math::f32 as math;
use std::collections::BTreeMap;

/// A place or a velocity in the world, in its units.
pub type Point = [f32; 3];

/// How the level falls with the distance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// Full up to `near`, then `near / distance` (-6 dB each time the distance doubles), and no
    /// lower after `far`.
    Inverse { near: f32, far: f32 },
    /// Full up to `near`, then in a straight line to silence at `far`.
    Linear { near: f32, far: f32 },
}

impl Curve {
    /// The gain at `distance`, from 1 down.
    #[must_use]
    pub fn gain(&self, distance: f32) -> f32 {
        match *self {
            Self::Inverse { near, far } => {
                let distance = math::clamp(distance, near, math::max(near, far));
                if distance > 0.0 { near / distance } else { 1.0 }
            }
            Self::Linear { near, far } => {
                if distance <= near {
                    1.0
                } else if distance >= far {
                    0.0
                } else {
                    1.0 - (distance - near) / (far - near)
                }
            }
        }
    }
}

/// Who hears: the camera, as a rule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Listener {
    pub at: Point,
    /// Of length 1, to the right of where the listener looks.
    pub right: Point,
}

impl Listener {
    /// At `eye`, looking at `target`, with the world's up along y, as the renderer has it. Straight
    /// down, the right is x.
    #[must_use]
    pub fn looking(eye: Point, target: Point) -> Self {
        let back = sub(eye, target);
        // y × back.
        let right = normalized([back[2], 0.0, -back[0]]).unwrap_or([1.0, 0.0, 0.0]);
        Self { at: eye, right }
    }
}

/// How a world sounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    pub curve: Curve,
    /// In units a second. Air is 343 m/s.
    pub speed_of_sound: f32,
    /// How much of the Doppler shift to hear: 0 none, 1 as in air.
    pub doppler: f32,
}

impl Default for Space {
    /// Full up to 1 unit away, half at 2, and as in air in metres.
    fn default() -> Self {
        Self {
            curve: Curve::Inverse {
                near: 1.0,
                far: 1_000.0,
            },
            speed_of_sound: 343.0,
            doppler: 1.0,
        }
    }
}

/// The pitch goes at most an octave up or down, however fast something moves.
const OCTAVE: f32 = 2.0;

/// A velocity takes about this long, in seconds, to follow a change: a place changes only at each
/// tick, and frames come between.
const SMOOTH: f32 = 0.1;

impl Space {
    /// How a listener hears a sound at `at` that moves with `velocity`, while the listener moves
    /// with `moving`. Velocities are in units a second.
    #[must_use]
    pub fn hear(&self, listener: &Listener, moving: Point, at: Point, velocity: Point) -> Steer {
        let offset = sub(at, listener.at);
        let distance = length(offset);
        if !distance.is_finite() {
            return Steer {
                gain: 0.0,
                pan: 0.0,
                pitch: 1.0,
            };
        }
        let gain = self.curve.gain(distance);
        let Some(towards) = normalized(offset) else {
            // On the listener: in the middle, and nothing moves towards it.
            return Steer {
                gain,
                pan: 0.0,
                pitch: 1.0,
            };
        };
        let pan = math::clamp(dot(towards, listener.right), -1.0, 1.0);
        // How fast the listener comes closer, and the sound.
        let c = self.speed_of_sound;
        let half = c / 2.0;
        let listener_closer = math::clamp(dot(moving, towards) * self.doppler, -half, half);
        let sound_closer = math::clamp(-dot(velocity, towards) * self.doppler, -half, half);
        let pitch = (c + listener_closer) / (c - sound_closer);
        let pitch = if pitch.is_finite() {
            math::clamp(pitch, 1.0 / OCTAVE, OCTAVE)
        } else {
            1.0
        };
        Steer { gain, pan, pitch }
    }
}

/// Somewhere a sound comes from, such as a goblin.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Emitter {
    at: Point,
    velocity: Point,
    /// Whether the last [`Scene::place`] named it.
    here: bool,
}

/// The listener and the emitters, as the game shows them each frame. Velocities follow from how
/// far each moved since the last frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    space: Space,
    listener: Option<(Listener, Point)>,
    /// By the number of what makes the sound, such as its entity. One that leaves keeps its last
    /// place while its sound may still play: see [`Scene::release`].
    emitters: BTreeMap<u64, Emitter>,
}

impl Scene {
    #[must_use]
    pub fn new(space: Space) -> Self {
        Self {
            space,
            listener: None,
            emitters: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn space(&self) -> &Space {
        &self.space
    }

    /// Where the listener and the emitters are now, `seconds` after the last time. A first time,
    /// or 0 seconds, gives no velocity.
    pub fn place(&mut self, listener: Listener, emitters: &BTreeMap<u64, Point>, seconds: f32) {
        let follow = if seconds > 0.0 && seconds.is_finite() {
            math::min(seconds / SMOOTH, 1.0)
        } else {
            0.0
        };
        let velocity = |before: Point, now: Point, was: Point| {
            if follow == 0.0 {
                // No time passed: no way to tell a velocity, and no Doppler left over.
                return [0.0; 3];
            }
            let raw = sub(now, before).map(|d| d / seconds);
            let v: Point = std::array::from_fn(|i| was[i] + (raw[i] - was[i]) * follow);
            if v.iter().all(|x| x.is_finite()) {
                v
            } else {
                [0.0; 3]
            }
        };
        let moving = match self.listener {
            Some((before, was)) => velocity(before.at, listener.at, was),
            None => [0.0; 3],
        };
        self.listener = Some((listener, moving));
        for (&id, &at) in emitters {
            let emitter = match self.emitters.get(&id) {
                Some(before) => Emitter {
                    at,
                    velocity: velocity(before.at, at, before.velocity),
                    here: true,
                },
                None => Emitter {
                    at,
                    velocity: [0.0; 3],
                    here: true,
                },
            };
            self.emitters.insert(id, emitter);
        }
        // One that left stands still where it was.
        for (id, emitter) in &mut self.emitters {
            if !emitters.contains_key(id) {
                emitter.velocity = [0.0; 3];
                emitter.here = false;
            }
        }
    }

    /// Forgets each emitter that the last [`Scene::place`] didn't name, unless `playing` says a
    /// sound still plays from it. Without this, a game that spawns and despawns keeps them all.
    pub fn release(&mut self, playing: impl Fn(u64) -> bool) {
        self.emitters
            .retain(|&id, emitter| emitter.here || playing(id));
    }

    /// How the sound of `emitter` is heard now. `None` without a listener or without that emitter:
    /// then it plays as if from the listener.
    #[must_use]
    pub fn hear(&self, emitter: u64) -> Option<Steer> {
        let (listener, moving) = self.listener?;
        let emitter = self.emitters.get(&emitter)?;
        Some(
            self.space
                .hear(&listener, moving, emitter.at, emitter.velocity),
        )
    }

    /// Forgets the emitters, such as when the game starts again. The listener stays.
    pub fn clear(&mut self) {
        self.emitters.clear();
    }
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(a: Point) -> f32 {
    math::sqrt(dot(a, a))
}

fn normalized(a: Point) -> Option<Point> {
    let length = length(a);
    (length > 0.0 && length.is_finite()).then(|| a.map(|x| x / length))
}
