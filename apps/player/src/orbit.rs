use crate::scene::{Throw, side};
use kepler_math::Vec3;
use kepler_render::View;
use std::f32::consts::FRAC_PI_2;

const NEAREST: f32 = 3.0;
const FURTHEST: f32 = 120.0;
/// Metres per second.
const THROW: f32 = 35.0;

/// A camera that turns around a point.
pub struct Orbit {
    target: Vec3,
    /// Around the vertical axis.
    yaw: f32,
    /// Up from the ground.
    pitch: f32,
    distance: f32,
    shadows: f32,
}

impl Orbit {
    /// Sees the whole pile.
    pub fn new(bodies: u16) -> Self {
        let side = f32::from(side(bodies));
        Self {
            target: Vec3::Y * (1.0 + side * 0.5),
            yaw: 0.6,
            pitch: 0.38,
            distance: 10.0 + side * 3.4,
            shadows: 14.0 + side * 3.0,
        }
    }

    /// By a movement of the mouse, in points. The scene follows the mouse.
    pub fn turn(&mut self, x: f32, y: f32) {
        self.yaw -= x * 0.006;
        // Stay above the floor, and don't turn over at the top.
        self.pitch = (self.pitch + y * 0.006).clamp(0.02, FRAC_PI_2 - 0.02);
    }

    /// 1 brings the target a step nearer, and -1 undoes that.
    pub fn zoom(&mut self, steps: f32) {
        self.distance = (self.distance * 0.9_f32.powf(steps)).clamp(NEAREST, FURTHEST);
    }

    pub fn view(&self) -> View {
        let (up, across) = self.pitch.sin_cos();
        let (x, z) = self.yaw.sin_cos();
        View {
            eye: self.target + Vec3::new(x * across, up, z * across) * self.distance,
            target: self.target,
            angle: 0.8,
            to_sun: Vec3::new(-0.7, 0.9, 0.1),
            shadows: self.shadows,
            // The edge of the floor is never seen.
            sight: 70.0 + self.distance,
        }
    }

    /// A ball from here to the middle of the picture.
    pub fn throw(&self) -> Throw {
        let view = self.view();
        let ahead = (view.target - view.eye) / self.distance;
        Throw {
            // Not in our face.
            from: view.eye + ahead * 1.5 - Vec3::Y * 0.4,
            // A bit up, because it falls on the way.
            velocity: (ahead + Vec3::Y * 0.1) * THROW,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
