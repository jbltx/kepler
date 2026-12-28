use crate::{
    scene::{Scene, Throw, bounds},
    show::Controls,
};
// A ball starts where the camera is, so the camera must have the same bits on every platform too.
use kepler_math::{Vec3, f32 as math};
use kepler_render::View;
use std::{f32::consts::FRAC_PI_2, time::Duration};

const NEAREST: f32 = 3.0;
/// Or where a large pile fits into the picture.
const FURTHEST: f32 = 70.0;
/// Between two edges of the picture.
const ANGLE: f32 = 0.8;
/// How much larger the picture is than the pile.
const MARGIN: f32 = 1.05;
/// How much wider the pile is after its fall.
const SPREAD: f32 = 1.6;
/// Where the camera looks, as a part of the height of the pile. The floor is wider than the top and
/// nearer to the eye, so it needs more room.
const MIDDLE: f32 = 0.4;
/// Metres per second.
const THROW: f32 = 35.0;
/// Metres per second, each second.
const GRAVITY: f32 = 9.81;
/// Balls fly to this height, because most of the pile soon lies on the floor.
const AIM: f32 = 1.5;

/// A camera that turns around a point.
pub struct Orbit {
    /// In the pile that it was made for.
    bodies: u16,
    /// The mouse only turns the camera while its button is down.
    dragging: bool,
    target: Vec3,
    /// Around the vertical axis.
    yaw: f32,
    /// Up from the ground.
    pitch: f32,
    distance: f32,
    furthest: f32,
    shadows: f32,
}

impl Orbit {
    /// Sees the whole pile before and after its fall, in a window of any shape.
    pub fn new(bodies: u16) -> Self {
        let [low, high] = bounds(bodies);
        let mut orbit = Self {
            bodies,
            dragging: false,
            target: Vec3::Y * (high.y * MIDDLE),
            yaw: 0.6,
            pitch: 0.38,
            distance: 0.0,
            furthest: FURTHEST,
            shadows: 14.0 + (high - low).length() * 0.7,
        };
        let back = orbit.back();
        // Never zero, because the pitch isn't a right angle.
        let right = Vec3::Y.cross(back).normalized().unwrap_or(Vec3::X);
        let up = back.cross(right);
        let zoom = MARGIN / math::tan(ANGLE * 0.5);
        for (y, wide) in [(low.y, SPREAD), (high.y, 1.0)] {
            for (x, z) in [
                (low.x, low.z),
                (low.x, high.z),
                (high.x, low.z),
                (high.x, high.z),
            ] {
                let corner = Vec3::new(x * wide, y, z * wide) - orbit.target;
                let aside = corner.dot(right).abs().max(corner.dot(up).abs());
                // A corner that is nearer to the eye looks larger.
                orbit.distance = orbit.distance.max(corner.dot(back) + aside * zoom);
            }
        }
        orbit.furthest = FURTHEST.max(orbit.distance);
        orbit
    }

    /// From the target to the eye.
    fn back(&self) -> Vec3 {
        let (up, across) = math::sin_cos(self.pitch);
        let (x, z) = math::sin_cos(self.yaw);
        Vec3::new(x * across, up, z * across)
    }

    /// By a movement of the mouse, in points. The scene follows the mouse.
    fn turn(&mut self, x: f32, y: f32) {
        self.yaw -= x * 0.006;
        // Stay above the floor, and don't turn over at the top.
        self.pitch = (self.pitch + y * 0.006).clamp(0.02, FRAC_PI_2 - 0.02);
    }

    /// A ball from here to the pile.
    pub fn throw(&self) -> Throw {
        let view = self.view();
        let ahead = (view.target - view.eye) / self.distance;
        // Not in our face.
        let from = view.eye + ahead * 1.5 - Vec3::Y * 0.4;
        let way = Vec3::new(self.target.x, AIM, self.target.z) - from;
        let seconds = way.length() / THROW;
        Throw {
            from,
            // A bit up, because it falls on the way.
            velocity: way / seconds + Vec3::Y * (GRAVITY * seconds * 0.5),
        }
    }
}

impl Controls<Scene> for Orbit {
    fn view(&self) -> View {
        View {
            eye: self.target + self.back() * self.distance,
            target: self.target,
            angle: ANGLE,
            to_sun: Vec3::new(-0.7, 0.9, 0.1),
            shadows: self.shadows,
            // The floor fades away before it ends, or nearly so for the largest piles.
            sight: 70.0 + self.distance * 1.5,
        }
    }

    /// It stays where it is.
    fn follow(&mut self, _: Vec3, _: Duration) {}

    fn reset(&mut self) {
        *self = Self::new(self.bodies);
    }

    fn zoom(&mut self, steps: f32) {
        self.distance = (self.distance * math::pow(0.9, steps)).clamp(NEAREST, self.furthest);
    }

    fn mouse(&mut self, x: f32, y: f32) {
        if self.dragging {
            self.turn(x, y);
        }
    }

    fn key(&mut self, key: &str, down: bool) -> Vec<Throw> {
        match (key, down) {
            ("Mouse.LeftButton", _) => self.dragging = down,
            ("Key.B", true) => return vec![self.throw()],
            _ => {}
        }
        vec![]
    }

    fn uses(&self, key: &str) -> bool {
        matches!(key, "Mouse.LeftButton" | "Key.B")
    }

    fn release(&mut self) -> Vec<Throw> {
        self.dragging = false;
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        player::Player,
        scene::{MOST_BODIES, Pile},
    };
    use kepler_render::Shape;

    /// How far from the middle of the picture a point is: 1 is at the edge.
    fn aside(view: &View, aspect: f32, p: Vec3) -> f32 {
        let m = view.matrix(aspect);
        let row = |r: usize| m[0][r] * p.x + m[1][r] * p.y + m[2][r] * p.z + m[3][r];
        assert!(row(3) > 0.0, "{p:?} is behind the eye");
        (row(0) / row(3)).abs().max((row(1) / row(3)).abs())
    }

    #[test]
    fn most_bodies_are_in_the_picture_after_the_fall() {
        for bodies in [1, 300, 1000] {
            let view = Orbit::new(bodies).view();
            let mut player = Player::new(Pile { bodies });
            for _ in 0..600 {
                player.step().unwrap();
            }
            let things = player.picture().things;
            let seen = things[1..]
                .iter()
                .filter(|thing| aside(&view, 1.0, thing.at.position) < 1.0)
                .count();
            // A few balls roll away.
            assert!(seen * 10 >= usize::from(bodies) * 9, "{bodies}: {seen}");
        }
    }

    #[test]
    fn all_bodies_are_in_the_first_picture() {
        for bodies in [0, 1, 2, 300, 1000, MOST_BODIES] {
            let view = Orbit::new(bodies).view();
            let things = Player::new(Pile { bodies }).picture().things;
            assert_eq!(things.len(), usize::from(bodies) + 1);
            for aspect in [0.3, 0.6, 1.0, 1.6, 3.5] {
                let mut furthest = 0.0_f32;
                // The first one is the floor.
                for thing in &things[1..] {
                    let reach = match thing.shape {
                        Shape::Box { half } => half.length(),
                        Shape::Sphere { radius } => radius,
                        Shape::Capsule { half, radius } => half + radius,
                    };
                    let from_target = (thing.at.position - view.target).length();
                    assert!(from_target + reach < view.shadows, "{bodies}: no shadow");
                    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                        for p in [axis * reach, axis * -reach] {
                            let p = thing.at.position + p;
                            furthest = furthest.max(aside(&view, aspect, p));
                        }
                    }
                }
                assert!(furthest < 1.0, "{bodies} at {aspect}: {furthest}");
                // Nor is a large pile tiny, unless the window is narrow.
                if bodies >= 300 && aspect >= 1.0 {
                    assert!(furthest > 0.6, "{bodies} at {aspect}: {furthest}");
                }
            }
        }
    }

    /// Or the same key would give another state in a browser than in a window.
    #[test]
    fn a_ball_starts_the_same_on_every_platform() {
        let mut orbit = Orbit::new(300);
        orbit.turn(31.0, -17.0);
        orbit.zoom(2.5);
        let Throw { from, velocity } = orbit.throw();
        let bits = |v: Vec3| [v.x, v.y, v.z].map(f32::to_bits);
        assert_eq!(bits(from), [0x4136_2f3f, 0x418d_1ac8, 0x41cf_501a]);
        assert_eq!(bits(velocity), [0xc143_b369, 0xc14c_4e5b, 0xc1de_b185]);
    }

    #[test]
    fn a_ball_flies_to_the_pile() {
        for (bodies, steps) in [(1, 0.0), (300, 0.0), (300, 9.0), (1000, 0.0)] {
            let mut orbit = Orbit::new(bodies);
            orbit.zoom(steps);
            // Alone, so that nothing is in its way.
            let mut player = Player::new(Pile { bodies: 0 });
            player.input(vec![orbit.throw()]);
            let mut nearest = f32::MAX;
            for _ in 0..180 {
                player.step().unwrap();
                let ball = player.picture().things[1].at.position;
                nearest = nearest.min((ball - Vec3::Y * AIM).length());
            }
            assert!(nearest < 1.5, "{bodies}, {steps}: {nearest}");
        }
    }

    #[test]
    fn the_camera_stays_above_the_floor_and_the_right_way_up() {
        let mut orbit = Orbit::new(1);
        for (y, steps) in [(-1e6, 1e3), (-1e6, -1e3), (1e6, -1e3), (1e6, 1e3)] {
            orbit.turn(123.0, y);
            orbit.zoom(steps);
            let View { eye, target, .. } = orbit.view();
            assert!(eye.y > 0.5, "{eye:?}");
            let away = (eye - target).length();
            assert!((NEAREST - 0.01..=FURTHEST + 0.01).contains(&away), "{away}");
            assert!((eye - target).cross(Vec3::Y).length() > 0.01, "{eye:?}");
        }
    }
}
