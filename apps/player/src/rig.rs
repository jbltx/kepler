//! A camera rig of a project (`presentation.cameras`), driven by the values of the project's input
//! actions. It knows no game: whatever keys or sticks the player binds to an action move the value
//! that the rig gives that action.

use kepler_math::{Quat, Vec3};
use kepler_project::{Axis, Camera};
use kepler_render::View;
use std::time::Duration;

/// Between the top and the bottom of the picture at zoom 1, in radians.
const ANGLE: f32 = 0.8;

/// In the order of [`Axis`].
const AXES: [Axis; 7] = [
    Axis::X,
    Axis::Y,
    Axis::Z,
    Axis::Yaw,
    Axis::Pitch,
    Axis::Roll,
    Axis::Zoom,
];

fn index(axis: Axis) -> usize {
    AXES.iter()
        .position(|a| *a == axis)
        .expect("each axis is in AXES")
}

/// A camera that moves as the actions of its controls say.
#[derive(Clone, Debug)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the generic project show of #946 drives it")
)]
pub struct Rig {
    camera: Camera,
    /// Where each axis goes, in the order of [`AXES`].
    wanted: [f32; 7],
    /// Where each axis is now: on the way to `wanted`, as the smoothing of its control says.
    shown: [f32; 7],
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the generic project show of #946 drives it")
)]
impl Rig {
    pub fn new(camera: Camera) -> Self {
        let start = start(&camera);
        Self {
            camera,
            wanted: start,
            shown: start,
        }
    }

    /// The name of its camera, as the project writes it.
    pub fn name(&self) -> &str {
        &self.camera.name
    }

    /// What the camera follows, a placement instance or a controller, if anything.
    pub fn follows(&self) -> Option<&str> {
        self.camera.follow.as_deref()
    }

    /// The value of an axis now.
    pub fn value(&self, axis: Axis) -> f32 {
        self.shown[index(axis)]
    }

    /// Moves each driven axis for `elapsed`, with `action` giving the value of an input action now,
    /// 0 for one that isn't pressed. A value that isn't finite counts as 0, so a wrong binding can't
    /// lose the camera.
    pub fn drive(&mut self, action: impl Fn(&str) -> f32, elapsed: Duration) {
        let seconds = elapsed.as_secs_f32();
        for control in &self.camera.controls {
            let i = index(control.axis);
            let pressed = Some(action(&control.action))
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            let mut wanted = self.wanted[i] + pressed * control.rate * seconds;
            if let Some(min) = control.min {
                wanted = wanted.max(min);
            }
            if let Some(max) = control.max {
                wanted = wanted.min(max);
            }
            self.wanted[i] = wanted;
            // After `smoothing` seconds, about two thirds of the gap are closed, at any frame rate.
            let kept = if control.smoothing > 0.0 {
                (-seconds / control.smoothing).exp()
            } else {
                0.0
            };
            self.shown[i] = wanted + (self.shown[i] - wanted) * kept;
        }
    }

    /// Back to where the project puts the camera at the start, as when the game starts again.
    pub fn reset(&mut self) {
        self.wanted = start(&self.camera);
        self.shown = self.wanted;
    }

    /// What the camera sees, with `focus` where what it follows is now. Without `follow`, its
    /// position is from the origin. A turn of yaw from the start turns the camera around what it
    /// follows, so the rig orbits it. The picture has no roll yet.
    pub fn view(&self, focus: Vec3) -> View {
        let [x, y, z, yaw, pitch, _roll, zoom] = self.shown;
        let origin = if self.camera.follow.is_some() {
            focus
        } else {
            Vec3::ZERO
        };
        let turn = Quat::from_axis_angle(Vec3::Y, (yaw - self.camera.rotation[0]).to_radians());
        let eye = origin + turn.rotate(Vec3::new(x, y, z));
        let facing = Quat::from_axis_angle(Vec3::Y, yaw.to_radians())
            * Quat::from_axis_angle(Vec3::X, -pitch.to_radians());
        let distance = (origin - eye).length().max(1.0);
        let zoom = if zoom > 0.0 { zoom } else { 1.0 };
        View {
            eye,
            target: eye + facing.rotate(Vec3::Z) * distance,
            angle: 2.0 * ((ANGLE * 0.5).tan() / zoom).atan(),
            to_sun: Vec3::new(-0.5, 1.0, 0.35),
            shadows: 10.0 + distance * 0.5,
            sight: 60.0 + distance * 2.0,
        }
    }
}

fn start(camera: &Camera) -> [f32; 7] {
    let [x, y, z] = camera.position;
    let [yaw, pitch, roll] = camera.rotation;
    [x, y, z, yaw, pitch, roll, camera.zoom]
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_project::Control;

    fn camera(smoothing: f32, min: Option<f32>, max: Option<f32>) -> Camera {
        Camera {
            name: "follow".into(),
            follow: Some("driven".into()),
            position: [0.0, 6.0, -10.0],
            rotation: [0.0, -25.0, 0.0],
            zoom: 1.0,
            controls: vec![Control {
                axis: Axis::Yaw,
                action: "Look".into(),
                rate: 90.0,
                min,
                max,
                smoothing,
            }],
        }
    }

    fn look(value: f32) -> impl Fn(&str) -> f32 {
        move |action| if action == "Look" { value } else { 0.0 }
    }

    const FRAME: Duration = Duration::from_millis(10);

    #[test]
    fn a_bound_action_turns_the_camera_at_its_rate() {
        let mut rig = Rig::new(camera(0.0, None, None));
        for _ in 0..100 {
            rig.drive(look(1.0), FRAME);
        }
        assert!(
            (rig.value(Axis::Yaw) - 90.0).abs() < 0.01,
            "{}",
            rig.value(Axis::Yaw)
        );
        for _ in 0..50 {
            rig.drive(look(-1.0), FRAME);
        }
        assert!((rig.value(Axis::Yaw) - 45.0).abs() < 0.01);
    }

    #[test]
    fn actions_of_no_control_and_values_that_arent_finite_do_nothing() {
        let mut rig = Rig::new(camera(0.0, None, None));
        rig.drive(|_| f32::NAN, FRAME);
        rig.drive(|a| if a == "MoveX" { 1.0 } else { 0.0 }, FRAME);
        assert!(rig.value(Axis::Yaw).abs() < f32::EPSILON);
        assert!((rig.value(Axis::Pitch) + 25.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_value_stays_within_its_limits() {
        let mut rig = Rig::new(camera(0.0, Some(-30.0), Some(30.0)));
        for _ in 0..100 {
            rig.drive(look(1.0), FRAME);
        }
        assert!((rig.value(Axis::Yaw) - 30.0).abs() < f32::EPSILON);
        for _ in 0..200 {
            rig.drive(look(-1.0), FRAME);
        }
        assert!((rig.value(Axis::Yaw) + 30.0).abs() < f32::EPSILON);
    }

    #[test]
    fn smoothing_closes_the_gap_in_the_same_time_at_any_frame_rate() {
        let mut fast = Rig::new(camera(0.1, None, None));
        let mut slow = Rig::new(camera(0.1, None, None));
        // A tenth of a second of turning, then as long again at rest.
        for _ in 0..40 {
            fast.drive(look(1.0), Duration::from_micros(2_500));
        }
        for _ in 0..4 {
            slow.drive(look(1.0), Duration::from_millis(25));
        }
        let (f, s) = (fast.value(Axis::Yaw), slow.value(Axis::Yaw));
        assert!(f > 0.0 && f < 9.0, "{f}");
        assert!((f - s).abs() < 1.0, "{f} {s}");
        for _ in 0..100 {
            fast.drive(look(0.0), FRAME);
        }
        assert!((fast.value(Axis::Yaw) - 9.0).abs() < 0.01);
    }

    #[test]
    fn the_rig_orbits_what_it_follows_and_resets() {
        let focus = Vec3::new(3.0, 0.5, 4.0);
        let mut rig = Rig::new(camera(0.0, None, None));
        assert_eq!((rig.name(), rig.follows()), ("follow", Some("driven")));
        let start = rig.view(focus);
        // At the start: behind and above what it follows, looking down toward it.
        assert!((start.eye - (focus + Vec3::new(0.0, 6.0, -10.0))).length() < 1e-4);
        assert!(start.target.y < start.eye.y && start.target.z > start.eye.z);
        for _ in 0..200 {
            rig.drive(look(1.0), FRAME);
        }
        // Half a turn: now in front of it, at the same distance.
        let turned = rig.view(focus);
        assert!(
            (turned.eye - (focus + Vec3::new(0.0, 6.0, 10.0))).length() < 1e-3,
            "{turned:?}"
        );
        assert!(turned.target.z < turned.eye.z);
        rig.reset();
        assert!((rig.view(focus).eye - start.eye).length() < 1e-6);
    }

    #[test]
    fn zoom_narrows_the_picture() {
        let mut camera = camera(0.0, None, None);
        camera.controls[0].axis = Axis::Zoom;
        let mut rig = Rig::new(camera);
        let wide = rig.view(Vec3::ZERO).angle;
        for _ in 0..100 {
            rig.drive(look(0.01), FRAME);
        }
        assert!((rig.value(Axis::Zoom) - 1.9).abs() < 1e-3);
        assert!(rig.view(Vec3::ZERO).angle < wide);
    }
}
