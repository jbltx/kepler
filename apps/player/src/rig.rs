//! A camera rig of a project (`presentation.cameras`), driven by the values of the project's input
//! actions. It knows no game: whatever keys or sticks the player binds to an action move the value
//! that the rig gives that action.

use kepler_math::{Quat, Vec3};
use kepler_project::{Axis, Camera, Frame, Turns};
use kepler_render::View;
use std::time::Duration;

/// Between the top and the bottom of the picture at zoom 1, in radians.
const ANGLE: f32 = 0.8;

/// Each time this many seconds pass, a framing camera goes about two thirds of the way to where
/// all that it frames fit. Slower than following one, so that one that leaves or comes back
/// doesn't jerk the picture.
const FRAMING: f32 = 0.4;

/// How deep a framing camera keeps each one that it frames, with its margin, beyond the eye: as
/// far beyond the renderer's near plane as that is from the eye, so that none is cut away.
const IN_FRONT: f32 = 2.0 * kepler_render::NEAR;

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
    /// For a camera that frames several: the middle it looks at and how far back it is, on the
    /// way to where all fit. `None` until it saw one of them.
    framed: Option<(Vec3, f32)>,
    /// How many times wider than high the picture is, once a view said it.
    aspect: Option<f32>,
}

impl Rig {
    pub fn new(camera: Camera) -> Self {
        let start = start(&camera);
        Self {
            camera,
            wanted: start,
            shown: start,
            framed: None,
            aspect: None,
        }
    }

    /// The name of its camera, as the project writes it.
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

    /// A camera that frames several goes on for `elapsed` to where all of `points` fit, the same
    /// way at any frame rate. Without points it stays where it is, so that it doesn't jump while
    /// none of them is there. Other cameras ignore it.
    pub fn frame(&mut self, points: &[Vec3], elapsed: Duration) {
        let Some(frame) = &self.camera.frame else {
            return;
        };
        let way = self.way();
        // As if at zoom 1, so that zoom makes them bigger or smaller.
        let up = tangent(1.0);
        let aspect = self.aspect.unwrap_or(1.0);
        // The angle of the view is for the shorter way across.
        let spans = if aspect >= 1.0 {
            [up * aspect, up]
        } else {
            [up, up / aspect]
        };
        let Some((middle, distance)) = fit(points, way, spans, frame) else {
            return;
        };
        self.framed = Some(match self.framed {
            None => (middle, distance),
            Some((was, back)) => {
                let left = (-elapsed.as_secs_f32() / FRAMING).exp();
                (middle.lerp(was, left), distance + (back - distance) * left)
            }
        });
    }

    /// The picture is `aspect` times wider than high from now on, for the fit of a camera that
    /// frames several. One that fitted them before any view said so, as at the start, goes at
    /// once to where they fit in this picture. A size that isn't one counts for nothing.
    pub fn shape(&mut self, aspect: f32) {
        if !(aspect.is_finite() && aspect > 0.0) {
            return;
        }
        if self.aspect.is_none() {
            self.framed = None;
        }
        self.aspect = Some(aspect);
    }

    /// From the middle of what the camera frames toward the camera: its `position`, moved by the
    /// controls of `x`, `y` and `z`, and orbited about the up axis by a turn of yaw.
    fn way(&self) -> Vec3 {
        let [x, y, z, yaw, ..] = self.shown;
        let orbit = Quat::from_axis_angle(Vec3::Y, (yaw - self.camera.rotation[0]).to_radians());
        // The loader refuses a way of [0, 0, 0]; a control can still lead there.
        orbit
            .rotate(Vec3::new(x, y, z))
            .normalized()
            .unwrap_or(Vec3::new(0.0, 0.0, -1.0))
    }

    /// What the camera sees, with `focus` where what it follows is now and `turned` how that is
    /// turned. With `follow`, the position is from what it follows and turns as that does, as
    /// much as the camera's `turns` says, and a turn of yaw from the start orbits the rig around
    /// it. Without `follow`, the camera stays where it is put, `focus` and `turned` count for
    /// nothing, and yaw only turns where it looks. A camera that frames several looks at their
    /// middle, as [`frame`](Self::frame) last put it, and `focus` and `turned` count for nothing.
    /// The picture has no roll yet.
    pub fn view(&self, focus: Vec3, turned: Quat) -> View {
        if let Some(frame) = &self.camera.frame {
            let (middle, distance) = self.framed.unwrap_or((Vec3::ZERO, frame.distance[0]));
            return view(
                middle + self.way() * distance,
                middle,
                distance,
                self.shown[6],
            );
        }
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
        view(eye, eye + facing.rotate(Vec3::Z) * distance, distance, zoom)
    }
}

/// The view from `eye` to `target`, `distance` away from what it shows.
fn view(eye: Vec3, target: Vec3, distance: f32, zoom: f32) -> View {
    View {
        eye,
        target,
        angle: 2.0 * tangent(zoom).atan(),
        to_sun: Vec3::new(-0.5, 1.0, 0.35),
        shadows: 10.0 + distance * 0.5,
        sight: 60.0 + distance * 2.0,
    }
}

/// The tangent of half the angle between the top and the bottom of the picture at `zoom`.
fn tangent(zoom: f32) -> f32 {
    let zoom = if zoom > 0.0 { zoom } else { 1.0 };
    (ANGLE * 0.5).tan() / zoom
}

/// The middle of `points` and how far from it, along `way`, a camera sees each of them with the
/// frame's margin around, each at least [`IN_FRONT`] deep. `spans` are the tangents of half the
/// angles across the picture, from side to side and from top to bottom. `None` without points.
fn fit(points: &[Vec3], way: Vec3, spans: [f32; 2], frame: &Frame) -> Option<(Vec3, f32)> {
    let first = *points.first()?;
    let (low, high) = points.iter().fold((first, first), |(low, high), p| {
        (
            Vec3::new(low.x.min(p.x), low.y.min(p.y), low.z.min(p.z)),
            Vec3::new(high.x.max(p.x), high.y.max(p.y), high.z.max(p.z)),
        )
    });
    let middle = low.lerp(high, 0.5);
    let ahead = -way;
    // Looking straight down or up, the sides of the picture lie along x.
    let side = Vec3::Y.cross(ahead).normalized().unwrap_or(Vec3::X);
    let up = ahead.cross(side);
    let [near, far] = frame.distance;
    let distance = points.iter().fold(near, |distance, p| {
        let from = *p - middle;
        let wide = (from.dot(side).abs() + frame.margin) / spans[0];
        let high = (from.dot(up).abs() + frame.margin) / spans[1];
        let deep = frame.margin + IN_FRONT;
        // One farther away than the middle needs less distance; one nearer needs more.
        distance.max(wide.max(high).max(deep) - from.dot(ahead))
    });
    Some((middle, distance.min(far)))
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
            frame: None,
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

    fn framing(distance: [f32; 2], margin: f32) -> Camera {
        let mut camera = camera(0.0, None, None);
        camera.follow = None;
        camera.rotation = [0.0, 0.0, 0.0];
        camera.frame = Some(Frame {
            names: vec!["Mover".into()],
            distance,
            margin,
        });
        camera
    }

    /// How far off the middle of the picture `point` is seen, in tangents of the angle from the
    /// way the view looks: up to half the [`ANGLE`] fits in its height.
    fn off_middle(view: &View, point: Vec3) -> f32 {
        let ahead = (view.target - view.eye).normalized().unwrap();
        let from = point - view.eye;
        let depth = from.dot(ahead);
        assert!(depth > 0.0, "{point:?} is behind {view:?}");
        (from - ahead * depth).length() / depth
    }

    #[test]
    fn a_framing_camera_looks_at_the_middle_and_moves_back_until_all_fit() {
        let mut rig = Rig::new(framing([2.0, 100.0], 1.0));
        let points = [
            Vec3::new(-6.0, 0.0, 0.0),
            Vec3::new(6.0, 0.0, 2.0),
            Vec3::new(0.0, 3.0, -2.0),
        ];
        rig.frame(&points, Duration::MAX);
        let view = rig.view(Vec3::new(50.0, 0.0, 0.0), Quat::IDENTITY);
        let middle = Vec3::new(0.0, 1.5, 0.0);
        assert!((view.target - middle).length() < 1e-4, "{view:?}");
        // From the way of its position, [0, 6, -10].
        let way = (view.eye - middle).normalized().unwrap();
        let wanted = Vec3::new(0.0, 6.0, -10.0).normalized().unwrap();
        assert!((way - wanted).length() < 1e-4, "{way:?}");
        let most = (ANGLE * 0.5).tan();
        let offs: Vec<f32> = points.iter().map(|p| off_middle(&view, *p)).collect();
        assert!(offs.iter().all(|off| *off < most), "{offs:?}");
        // Not farther than it needs: the widest one is near the edge.
        assert!(offs.iter().any(|off| *off > most * 0.75), "{offs:?}");
    }

    #[test]
    fn a_framing_camera_stays_between_its_nearest_and_farthest() {
        let mut rig = Rig::new(framing([4.0, 20.0], 0.5));
        let back = |rig: &Rig| {
            let view = rig.view(Vec3::ZERO, Quat::IDENTITY);
            (view.eye - view.target).length()
        };
        assert!(
            (back(&rig) - 4.0).abs() < 1e-4,
            "at the nearest before it saw any"
        );
        rig.frame(&[Vec3::new(1.0, 2.0, 3.0)], Duration::MAX);
        assert!(
            (back(&rig) - 4.0).abs() < 1e-4,
            "one alone is seen from the nearest"
        );
        let far = [Vec3::new(-500.0, 0.0, 0.0), Vec3::new(500.0, 0.0, 0.0)];
        rig.frame(&far, Duration::MAX);
        assert!((back(&rig) - 20.0).abs() < 1e-4, "never farther");
        // Straight above, the sides are along x.
        let mut camera = framing([1.0, 100.0], 0.0);
        camera.position = [0.0, 10.0, 0.0];
        let mut above = Rig::new(camera);
        let wide = [Vec3::new(-10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)];
        above.frame(&wide, Duration::MAX);
        let view = above.view(Vec3::ZERO, Quat::IDENTITY);
        assert!((view.eye - Vec3::new(0.0, 10.0 / (ANGLE * 0.5).tan(), 0.0)).length() < 1e-3);
    }

    /// The way there takes the same time at any frame rate, and when one of them leaves the
    /// picture doesn't jump: without any it stays.
    #[test]
    fn a_framing_camera_moves_by_time_and_doesnt_jump() {
        let two = [Vec3::new(-8.0, 0.0, 0.0), Vec3::new(8.0, 0.0, 0.0)];
        let one = [Vec3::new(8.0, 0.0, 0.0)];
        let mut fast = Rig::new(framing([2.0, 100.0], 1.0));
        let mut slow = fast.clone();
        fast.frame(&two, Duration::MAX);
        slow.frame(&two, Duration::MAX);
        let before = fast.view(Vec3::ZERO, Quat::IDENTITY);
        // The first one leaves.
        fast.frame(&one, FRAME);
        let step = fast.view(Vec3::ZERO, Quat::IDENTITY);
        assert!((step.target - before.target).length() < 0.3, "{step:?}");
        assert!((step.eye - before.eye).length() < 1.0, "{step:?}");
        for _ in 0..39 {
            fast.frame(&one, FRAME);
        }
        slow.frame(&one, Duration::from_millis(400));
        let (f, s) = (
            fast.view(Vec3::ZERO, Quat::IDENTITY),
            slow.view(Vec3::ZERO, Quat::IDENTITY),
        );
        assert!((f.eye - s.eye).length() < 1e-3, "{f:?} {s:?}");
        // About two thirds of the way to the one left, after FRAMING.
        assert!(
            (s.target.x - 8.0 * (1.0 - (-1f32).exp())).abs() < 1e-3,
            "{s:?}"
        );
        // None is there: it stays.
        slow.frame(&[], Duration::from_secs(5));
        assert_eq!(slow.view(Vec3::ZERO, Quat::IDENTITY), s);
        // It comes back: on its way again, from where it was.
        slow.frame(&two, FRAME);
        let back = slow.view(Vec3::ZERO, Quat::IDENTITY);
        assert!((back.target - s.target).length() < 0.3, "{back:?}");
    }

    #[test]
    fn yaw_orbits_a_framing_camera_and_other_cameras_frame_nothing() {
        let mut framed = framing([2.0, 100.0], 1.0);
        framed.position = [0.0, 0.0, -1.0];
        let mut rig = Rig::new(framed);
        let points = [Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 12.0)];
        rig.frame(&points, Duration::MAX);
        for _ in 0..100 {
            rig.drive(look(1.0), FRAME);
        }
        // A quarter turn: from -x now, at the same distance.
        rig.frame(&points, Duration::MAX);
        let view = rig.view(Vec3::ZERO, Quat::IDENTITY);
        let from = view.eye - view.target;
        assert!(from.x < 0.0 && from.z.abs() < 1e-3, "{view:?}");
        let mut follows = Rig::new(camera(0.0, None, None));
        let before = follows.view(Vec3::new(1.0, 1.0, 1.0), Quat::IDENTITY);
        follows.frame(&points, Duration::MAX);
        assert_eq!(
            follows.view(Vec3::new(1.0, 1.0, 1.0), Quat::IDENTITY),
            before
        );
        assert_eq!(follows.framed, None);
    }

    /// Where `point` lands in the picture of `view`, `aspect` times wider than high, as the
    /// renderer projects it: x and y from -1 to 1 across it, and its depth from the eye.
    fn projected(view: &View, aspect: f32, point: Vec3) -> (f32, f32, f32) {
        let m = view.matrix(aspect);
        let row = |r: usize| m[0][r] * point.x + m[1][r] * point.y + m[2][r] * point.z + m[3][r];
        let w = row(3);
        (row(0) / w, row(1) / w, w)
    }

    /// Each view fits them into its own picture: a tall one crops nobody at the sides, and a wide
    /// one comes nearer when they stand side by side, as far as its width allows.
    #[test]
    fn a_framing_camera_fits_the_shape_of_the_picture() {
        let points = [Vec3::new(-10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)];
        let mut back = vec![];
        for aspect in [0.4, 1.0, 2.5] {
            let mut rig = Rig::new(framing([1.0, 200.0], 0.5));
            rig.shape(aspect);
            rig.frame(&points, Duration::MAX);
            let view = rig.view(Vec3::ZERO, Quat::IDENTITY);
            let xs: Vec<f32> = (points.iter())
                .map(|p| projected(&view, aspect, *p).0.abs())
                .collect();
            assert!(xs.iter().all(|x| *x < 1.0), "{aspect}: {xs:?}");
            assert!(
                xs.iter().any(|x| *x > 0.8),
                "{aspect}: not nearer than it can: {xs:?}"
            );
            back.push((view.eye - view.target).length());
            // Stood one above the other, they fit its height.
            let tall = [Vec3::new(0.0, -10.0, 0.0), Vec3::new(0.0, 10.0, 0.0)];
            rig.frame(&tall, Duration::MAX);
            let view = rig.view(Vec3::ZERO, Quat::IDENTITY);
            let ys: Vec<f32> = (tall.iter())
                .map(|p| projected(&view, aspect, *p).1.abs())
                .collect();
            assert!(ys.iter().all(|y| *y < 1.0), "{aspect}: {ys:?}");
            assert!(ys.iter().any(|y| *y > 0.8), "{aspect}: {ys:?}");
        }
        // The angle of the view is for the shorter way across: a tall picture is as wide as a
        // square one.
        assert!(
            back[2] < back[1] && (back[1] - back[0]).abs() < 1e-4,
            "{back:?}"
        );
        // Before a view said its shape, it fits a square, then goes at once to the real one.
        let mut rig = Rig::new(framing([1.0, 200.0], 0.5));
        rig.frame(&points, Duration::MAX);
        rig.shape(2.5);
        rig.frame(&points, FRAME);
        let view = rig.view(Vec3::ZERO, Quat::IDENTITY);
        assert!(((view.eye - view.target).length() - back[2]).abs() < 1e-3);
        // A size that isn't one changes nothing.
        rig.shape(f32::NAN);
        rig.shape(0.0);
        assert_eq!(rig.aspect, Some(2.5));
    }

    /// Without a margin, with one nearer than the other along the view, the camera doesn't sit on
    /// the nearer one: it stays beyond the near plane.
    #[test]
    fn a_framing_camera_keeps_each_beyond_the_near_plane() {
        let mut camera = framing([0.01, 100.0], 0.0);
        camera.position = [0.0, 0.0, -1.0];
        let mut rig = Rig::new(camera);
        rig.shape(1.0);
        let points = [Vec3::new(0.0, 0.0, -3.0), Vec3::new(0.0, 0.0, 3.0)];
        rig.frame(&points, Duration::MAX);
        let view = rig.view(Vec3::ZERO, Quat::IDENTITY);
        for point in points {
            let (.., depth) = projected(&view, 1.0, point);
            assert!(
                depth >= 2.0 * kepler_render::NEAR - 1e-4,
                "{point:?}: {depth}"
            );
        }
        // Not farther than the farthest distance, though.
        let mut camera = framing([0.01, 1.0], 0.0);
        camera.position = [0.0, 0.0, -1.0];
        let mut rig = Rig::new(camera);
        rig.frame(&[Vec3::new(0.0, 0.0, -30.0), Vec3::ZERO], Duration::MAX);
        let view = rig.view(Vec3::ZERO, Quat::IDENTITY);
        assert!(((view.eye - view.target).length() - 1.0).abs() < 1e-4);
    }

    /// Zoom brings them nearer in the picture: the camera stays where it fits them at zoom 1.
    #[test]
    fn zoom_makes_what_a_camera_frames_bigger() {
        let points = [Vec3::new(-4.0, 0.0, 0.0), Vec3::new(4.0, 1.0, 2.0)];
        let mut rig = Rig::new(framing([1.0, 100.0], 0.5));
        rig.shape(1.5);
        rig.frame(&points, Duration::MAX);
        let wide = rig.view(Vec3::ZERO, Quat::IDENTITY);
        rig.shown[index(Axis::Zoom)] = 2.0;
        rig.frame(&points, Duration::MAX);
        let near = rig.view(Vec3::ZERO, Quat::IDENTITY);
        assert!((near.eye - wide.eye).length() < 1e-4, "{near:?} {wide:?}");
        let x = |view: &View| projected(view, 1.5, points[0]).0;
        assert!(
            (x(&near) - 2.0 * x(&wide)).abs() < 1e-3,
            "{} {}",
            x(&near),
            x(&wide)
        );
    }
}
