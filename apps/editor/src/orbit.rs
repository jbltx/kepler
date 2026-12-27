//! The camera, with the controls of the player.

use kepler_math::Vec3;
use kepler_render::View;
use std::f32::consts::FRAC_PI_2;

const NEAREST: f32 = 3.0;
const FURTHEST: f32 = 90.0;

/// Turns around a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    /// Around the vertical axis.
    yaw: f32,
    /// Up from the ground.
    pitch: f32,
    distance: f32,
}

impl Default for Orbit {
    fn default() -> Self {
        Self {
            yaw: 0.6,
            pitch: 0.38,
            distance: 24.0,
        }
    }
}

impl Orbit {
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
        let target = Vec3::Y * 2.5;
        let (up, across) = self.pitch.sin_cos();
        let (x, z) = self.yaw.sin_cos();
        View {
            eye: target + Vec3::new(x * across, up, z * across) * self.distance,
            target,
            angle: 0.8,
            to_sun: Vec3::new(-0.7, 0.9, 0.1),
            shadows: 25.0,
            sight: 70.0 + self.distance * 1.5,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_camera_stays_above_the_floor_and_the_right_way_up() {
        for (y, steps) in [(-1e6, 1e3), (-1e6, -1e3), (1e6, -1e3), (1e6, 1e3)] {
            let mut orbit = Orbit::default();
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
