//! A camera rig of a project (`presentation.cameras`), driven by the values of the project's input
//! actions. It knows no game: whatever keys or sticks the player binds to an action move the value
//! that the rig gives that action.

use kepler_math::{Quat, Vec3};
use kepler_project::{Axis, Camera, Turns};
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
pub struct Rig {
    camera: Camera,
    /// Where each axis goes, in the order of [`AXES`].
    wanted: [f32; 7],
    /// Where each axis is now: on the way to `wanted`, as the smoothing of its control says.
    shown: [f32; 7],
}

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
    #[cfg_attr(not(test), expect(dead_code, reason = "only the tests ask yet"))]
    pub fn name(&self) -> &str {
        &self.camera.name
    }

    /// What the camera follows, a placement instance or a controller, if anything.
    #[cfg_attr(not(test), expect(dead_code, reason = "only the tests ask yet"))]
    pub fn follows(&self) -> Option<&str> {
        self.camera.follow.as_deref()
    }

    /// The value of an axis now.
    #[cfg_attr(not(test), expect(dead_code, reason = "only the tests ask yet"))]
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
            let (min, max) = (
                control.min.unwrap_or(f32::NEG_INFINITY),
                control.max.unwrap_or(f32::INFINITY),
            );
            // A start outside the limits jumps into them, as a press would.
            let from = self.wanted[i].max(min).min(max);
            let speed = pressed * control.rate;
            let wanted = (from + speed * seconds).max(min).min(max);
            // The wanted value moves at `speed` until it reaches a limit, then rests there.
            let moving = if speed == 0.0 {
                0.0
            } else {
                ((wanted - from) / speed).clamp(0.0, seconds)
            };
            self.wanted[i] = wanted;
            self.shown[i] = if control.smoothing > 0.0 {
                let shown = follow(self.shown[i], from, speed, moving, control.smoothing);
                follow(shown, wanted, 0.0, seconds - moving, control.smoothing)
            } else {
                wanted
            };
        }
    }

    /// Back to where the project puts the camera at the start, as when the game starts again.
    pub fn reset(&mut self) {
        self.wanted = start(&self.camera);
        self.shown = self.wanted;
    }

    /// What the camera sees, with `focus` where what it follows is now and `turned` how that is
    /// turned. With `follow`, the position is from what it follows and turns as that does, as
    /// much as the camera's `turns` says, and a turn of yaw from the start orbits the rig around
    /// it. Without `follow`, the camera stays where it is put, `focus` and `turned` count for
    /// nothing, and yaw only turns where it looks. The picture has no roll yet.
    pub fn view(&self, focus: Vec3, turned: Quat) -> View {
        let [x, y, z, yaw, pitch, _roll, zoom] = self.shown;
        let turned = match self.camera.turns {
            Turns::All => turned,
            Turns::Heading => heading(turned),
            Turns::None => Quat::IDENTITY,
        };
        let offset = Vec3::new(x, y, z);
        let look = Quat::from_axis_angle(Vec3::Y, yaw.to_radians())
            * Quat::from_axis_angle(Vec3::X, -pitch.to_radians());
        let (origin, eye, facing) = if self.camera.follow.is_some() {
            let orbit =
                Quat::from_axis_angle(Vec3::Y, (yaw - self.camera.rotation[0]).to_radians());
            let eye = focus + (turned * orbit).rotate(offset);
            (focus, eye, turned * look)
        } else {
            (Vec3::ZERO, offset, look)
        };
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

/// Where a value at `shown` is after `seconds`, on its way to a wanted value that starts at `from`
/// and moves at `speed`. After `smoothing` seconds, about two thirds of the gap to a value at rest
/// are closed. Solved exactly, so a frame of any length gives the same as many short ones.
fn follow(shown: f32, from: f32, speed: f32, seconds: f32, smoothing: f32) -> f32 {
    // A moving value is trailed by `speed * smoothing` once the start no longer shows.
    let lag = speed * smoothing;
    let kept = (-seconds / smoothing).exp();
    from + speed * seconds - lag + (shown - from + lag) * kept
}

/// The turn of `turned` about the up axis: its twist about +y. A roll or a pitch alone has none.
/// Upside down, half a turn about a level axis, there is no twist to find, and it gives none.
fn heading(turned: Quat) -> Quat {
    Quat {
        x: 0.0,
        y: turned.y,
        z: 0.0,
        w: turned.w,
    }
    .normalized()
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
            turns: Turns::All,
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
        for _ in 0..100 {
            fast.drive(look(1.0), Duration::from_millis(1));
        }
        slow.drive(look(1.0), Duration::from_millis(100));
        let (f, s) = (fast.value(Axis::Yaw), slow.value(Axis::Yaw));
        // 9 degrees wanted, trailed by 9 * (1 - e^-1) of them.
        assert!((s - 9.0 / 1f32.exp()).abs() < 1e-3, "{s}");
        assert!((f - s).abs() < 1e-3, "{f} {s}");
        for _ in 0..100 {
            fast.drive(look(0.0), FRAME);
        }
        slow.drive(look(0.0), Duration::from_secs(1));
        assert!((fast.value(Axis::Yaw) - 9.0).abs() < 0.01);
        assert!((fast.value(Axis::Yaw) - slow.value(Axis::Yaw)).abs() < 1e-3);
    }

    #[test]
    fn smoothing_is_the_same_at_any_frame_rate_when_a_limit_is_reached_within_a_frame() {
        let mut fast = Rig::new(camera(0.1, None, Some(4.5)));
        let mut slow = Rig::new(camera(0.1, None, Some(4.5)));
        // The limit is reached after half of the frame.
        for _ in 0..100 {
            fast.drive(look(1.0), Duration::from_millis(1));
        }
        slow.drive(look(1.0), Duration::from_millis(100));
        let (f, s) = (fast.value(Axis::Yaw), slow.value(Axis::Yaw));
        assert!(s > 0.0 && s < 4.5, "{s}");
        assert!((f - s).abs() < 1e-3, "{f} {s}");
    }

    #[test]
    fn the_offset_turns_with_what_the_camera_follows() {
        let focus = Vec3::new(3.0, 0.5, 4.0);
        let rig = Rig::new(camera(0.0, None, None));
        let turned = Quat::from_axis_angle(Vec3::Y, core::f32::consts::FRAC_PI_2);
        let view = rig.view(focus, turned);
        // Still behind it: its back now points down -x.
        assert!(
            (view.eye - (focus + Vec3::new(-10.0, 6.0, 0.0))).length() < 1e-4,
            "{view:?}"
        );
        // And still looking toward it.
        assert!(view.target.x > view.eye.x && view.target.y < view.eye.y);
    }

    /// With `heading`, a camera behind a body that rolls stays level and behind it, and one behind
    /// a body that turns about the up axis turns with it. With `none` it turns with neither.
    #[test]
    fn a_camera_can_turn_only_with_the_heading_or_not_at_all() {
        let focus = Vec3::new(3.0, 0.5, 4.0);
        let behind = focus + Vec3::new(0.0, 6.0, -10.0);
        let mut camera = camera(0.0, None, None);
        camera.turns = Turns::Heading;
        let rig = Rig::new(camera.clone());
        let quarter = core::f32::consts::FRAC_PI_2;
        let level = |v: &View, eye: Vec3| (v.eye - eye).length() < 1e-4 && v.target.y < v.eye.y;
        // Rolling forward along +z, about +x, at many angles, and about a slanted level axis.
        for roll in 1..12 {
            let rolled = Quat::from_axis_angle(Vec3::X, roll as f32 * 0.5);
            let view = rig.view(focus, rolled);
            assert!(level(&view, behind), "rolled {roll}: {view:?}");
            let slanted = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 1.0), roll as f32 * 0.5);
            assert!(level(&rig.view(focus, slanted), behind), "slanted {roll}");
        }
        // A quarter turn about the up axis, then rolled: behind it, its back down -x.
        let turned = Quat::from_axis_angle(Vec3::Y, quarter);
        let rolled = turned * Quat::from_axis_angle(Vec3::X, 1.0);
        let view = rig.view(focus, rolled);
        assert!(level(&view, focus + Vec3::new(-10.0, 6.0, 0.0)), "{view:?}");
        // The whole rotation tumbles with the roll.
        camera.turns = Turns::All;
        let tumbling = Rig::new(camera.clone()).view(focus, Quat::from_axis_angle(Vec3::X, 1.0));
        assert!(!level(&tumbling, behind), "{tumbling:?}");
        camera.turns = Turns::None;
        let still = Rig::new(camera).view(focus, rolled);
        assert!(level(&still, behind), "{still:?}");
    }

    #[test]
    fn a_camera_that_follows_nothing_stays_where_it_is_put_as_it_turns() {
        let mut camera = camera(0.0, None, None);
        camera.follow = None;
        let mut rig = Rig::new(camera);
        let turned = Quat::from_axis_angle(Vec3::Y, 1.0);
        let start = rig.view(Vec3::new(5.0, 5.0, 5.0), turned);
        assert!((start.eye - Vec3::new(0.0, 6.0, -10.0)).length() < 1e-6);
        for _ in 0..100 {
            rig.drive(look(1.0), FRAME);
        }
        let view = rig.view(Vec3::ZERO, Quat::IDENTITY);
        assert!((view.eye - start.eye).length() < 1e-6, "{view:?}");
        // It looks along +x now, a quarter turn from +z.
        let facing = view.target - view.eye;
        assert!(facing.x > 0.0 && facing.z.abs() < 1e-3, "{facing:?}");
    }

    #[test]
    fn the_rig_orbits_what_it_follows_and_resets() {
        let focus = Vec3::new(3.0, 0.5, 4.0);
        let mut rig = Rig::new(camera(0.0, None, None));
        assert_eq!((rig.name(), rig.follows()), ("follow", Some("driven")));
        let start = rig.view(focus, Quat::IDENTITY);
        // At the start: behind and above what it follows, looking down toward it.
        assert!((start.eye - (focus + Vec3::new(0.0, 6.0, -10.0))).length() < 1e-4);
        assert!(start.target.y < start.eye.y && start.target.z > start.eye.z);
        for _ in 0..200 {
            rig.drive(look(1.0), FRAME);
        }
        // Half a turn: now in front of it, at the same distance.
        let turned = rig.view(focus, Quat::IDENTITY);
        assert!(
            (turned.eye - (focus + Vec3::new(0.0, 6.0, 10.0))).length() < 1e-3,
            "{turned:?}"
        );
        assert!(turned.target.z < turned.eye.z);
        rig.reset();
        assert!((rig.view(focus, Quat::IDENTITY).eye - start.eye).length() < 1e-6);
    }

    #[test]
    fn zoom_narrows_the_picture() {
        let mut camera = camera(0.0, None, None);
        camera.controls[0].axis = Axis::Zoom;
        let mut rig = Rig::new(camera);
        let wide = rig.view(Vec3::ZERO, Quat::IDENTITY).angle;
        for _ in 0..100 {
            rig.drive(look(0.01), FRAME);
        }
        assert!((rig.value(Axis::Zoom) - 1.9).abs() < 1e-3);
        assert!(rig.view(Vec3::ZERO, Quat::IDENTITY).angle < wide);
    }
}
