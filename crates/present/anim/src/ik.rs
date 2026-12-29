//! A small two-bone IK for the picture: it holds each `planted` marker where it touched the floor,
//! and moves each `reach` marker to the target that the game gives.
//!
//! A marker moves with the two bones of its limb ([`Model::limb`]): the thigh and the shin for a
//! foot, the upper arm and the forearm for a hand. The knee or the elbow stays in the plane where
//! the clip bends it, so it never flips. When the toes and the ankle of one foot are both held,
//! the ankle goes first, and then only the foot turns, to put the toes on theirs.
//!
//! [`Ik`] keeps where each planted marker touched the floor, in the world. The picture calls
//! [`Ik::update`] once a tick and [`Ik::pose`] for each frame. [`Model::measure`] plays a clip
//! through the same, so the gate measures what the picture shows.

use crate::{Constraint, Marker, Matrix, Model, Pose, markers::is_foot};
use kepler_math::{
    Quat, Vec3,
    f32::{clamp, max},
};

/// Seconds of the clip over which a marker lets go after its window, and a reaching one comes in
/// before it. A planted foot that slid 7 cm would pop that far in one frame without it.
pub const FADE: f32 = 0.1;

/// The sine of the angle between the two bones of a limb below which [`Model::two_bone`] takes the
/// limb as straight. Well above the rounding of `f32`, and far below a bend a clip means.
const STRAIGHT: f32 = 1e-3;

/// Where the planted markers of one clip touched the floor, in the world. Only the picture keeps
/// it, so it never changes a state hash.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ik {
    clip: Option<usize>,
    /// One for each marker of the clip: where it is held, and whether it was inside a window at
    /// the last update. A pin outside a window still holds while it fades.
    pins: Vec<Option<(Vec3, bool)>>,
}

impl Ik {
    /// Holds each planted marker of `clip` that comes into a window at `seconds` where it is now,
    /// and lets go of those whose fade has ended. `place` takes the model's space to the world's.
    /// A new clip starts with nothing held.
    pub fn update(&mut self, model: &Model, clip: Option<usize>, seconds: f32, place: &Matrix) {
        let markers = markers(model, clip);
        if self.clip != clip || self.pins.len() != markers.len() {
            self.clip = clip;
            self.pins = vec![None; markers.len()];
        }
        let (length, loops) = timing(model, clip);
        let mut landing = vec![];
        for (i, (pin, marker)) in self.pins.iter_mut().zip(markers).enumerate() {
            if marker.constraint != Constraint::Planted {
                continue;
            }
            if marker.inside(seconds) {
                if !matches!(pin, Some((_, true))) {
                    *pin = None;
                    landing.push(i);
                }
            } else if weight(marker, seconds, length, loops) <= 0.0 {
                *pin = None;
            } else if let Some((_, was)) = pin {
                *was = false;
            }
        }
        if landing.is_empty() {
            return;
        }
        // Where the picture shows it, with what is already held: a toe lands where the held
        // ankle puts it, so that both can stay.
        let globals = model.globals(&self.pose(model, clip, seconds, place, &[]));
        for i in landing {
            let marker = &markers[i];
            self.pins[i] = Some((place.point(globals[marker.bone].point(marker.offset)), true));
        }
    }

    /// The pose of `clip` at `seconds`, with its planted markers on their pins and its reaching
    /// markers on their targets, which are in the world. `place` takes the model's space to the
    /// world's.
    #[must_use]
    pub fn pose(
        &self,
        model: &Model,
        clip: Option<usize>,
        seconds: f32,
        place: &Matrix,
        targets: &[(&str, Vec3)],
    ) -> Pose {
        let mut pose = model.pose(clip, seconds);
        let Some(inverse) = place.inverse() else {
            return pose;
        };
        let (length, loops) = timing(model, clip);
        let markers = markers(model, clip);
        let mut goals = vec![];
        for (i, marker) in markers.iter().enumerate() {
            let weight = weight(marker, seconds, length, loops);
            if weight <= 0.0 {
                continue;
            }
            let at = match &marker.constraint {
                Constraint::Planted if self.clip == clip => {
                    self.pins.get(i).copied().flatten().map(|(at, _)| at)
                }
                Constraint::Reach { target, .. } => targets
                    .iter()
                    .find(|(name, _)| name == target)
                    .map(|&(_, at)| at),
                _ => None,
            };
            if let Some(at) = at {
                goals.push((marker, inverse.point(at), weight));
            }
        }
        // Nearer the root first, so that a foot is held before its toes. A bone between the limb
        // and the marker that an earlier goal holds: turn only below it.
        goals.sort_by_key(|(marker, ..)| model.depth(marker.bone));
        let mut held = vec![];
        for (marker, target, weight) in goals {
            let globals = model.globals(&pose);
            let at = globals[marker.bone].point(marker.offset);
            let goal = at + (target - at) * weight;
            let Some([upper, lower]) = model.limb(marker.bone) else {
                continue;
            };
            let mut below = Some(marker.bone);
            while let Some(bone) = below.filter(|&b| b != lower) {
                if held.contains(&bone) {
                    model.aim(&mut pose, bone, at, goal);
                    break;
                }
                below = model.nodes[bone].parent;
            }
            // With the ankle held, the toes are there already, and this changes nothing. While the
            // ankle lets go, the leg takes the rest, and more and more of it.
            model.two_bone(&mut pose, [upper, lower], marker, goal);
            held.push(marker.bone);
        }
        pose
    }
}

impl Model {
    /// The two bones that move `bone`, the upper one first: its two nearest ancestors that aren't
    /// [`FEET`](crate::FEET), because the toes hang from the ankle. `None` near the root.
    #[must_use]
    pub fn limb(&self, bone: usize) -> Option<[usize; 2]> {
        let mut found = vec![];
        let mut node = self.nodes.get(bone)?.parent;
        while let Some(n) = node {
            if found.len() == 2 {
                break;
            }
            if !self.nodes[n].name.as_deref().is_some_and(is_foot) {
                found.push(n);
            }
            node = self.nodes[n].parent;
        }
        match found[..] {
            [lower, upper] => Some([upper, lower]),
            _ => None,
        }
    }

    /// Turns `upper` and `lower` in `pose` so that the point `marker` comes to `goal`, in the
    /// model's space, or as near as the limb reaches. The middle joint stays on the side where
    /// the clip bends it.
    pub fn two_bone(
        &self,
        pose: &mut Pose,
        [upper, lower]: [usize; 2],
        marker: &Marker,
        goal: Vec3,
    ) {
        let globals = self.globals(pose);
        let a = globals[upper].point(Vec3::ZERO);
        let b = globals[lower].point(Vec3::ZERO);
        let c = globals[marker.bone].point(marker.offset);
        let (l1, l2) = ((b - a).length(), (c - b).length());
        let to = goal - a;
        // A goal right at the root gives no direction: fold the limb along the clip's own.
        let dir = to.normalized().or_else(|| (c - a).normalized());
        let (Some(dir), true) = (dir, l1 > 0.0 && l2 > 0.0) else {
            return;
        };
        let d = clamp(to.length(), (l1 - l2).abs(), l1 + l2);
        // The middle joint stays in the plane where the clip bends the limb, on the same side.
        // The part of the upper bone square to the goal's line would flip once the goal crosses
        // that bone. A straight limb gives no plane, and then that part is all there is. A nearly
        // straight one gives a plane whose side can flip from one frame to the next, so the plane
        // counts only once the bend is clear of rounding, measured against the bones' lengths.
        let bend = (b - a).cross(c - b);
        let side = (bend.length() > STRAIGHT * l1 * l2)
            .then(|| dir.cross(bend).normalized())
            .flatten()
            .or_else(|| ((b - a) - dir * (b - a).dot(dir)).normalized())
            .unwrap_or_else(|| square_to(dir));
        // With bones of one length, a goal at the root folds the limb flat: d is zero.
        let along = if d > 0.0 {
            clamp((l1 * l1 - l2 * l2 + d * d) / (2.0 * d), -l1, l1)
        } else {
            0.0
        };
        let out = max(l1 * l1 - along * along, 0.0).sqrt();
        let middle = a + dir * along + side * out;
        self.turn(pose, &globals, upper, b - a, middle - a);
        let globals = self.globals(pose);
        let b = globals[lower].point(Vec3::ZERO);
        let c = globals[marker.bone].point(marker.offset);
        self.turn(pose, &globals, lower, c - b, a + dir * d - b);
    }

    /// Turns `bone` in `pose` about its origin so that `at`, a point that moves with it, points
    /// at `goal`. Both are in the model's space.
    pub fn aim(&self, pose: &mut Pose, bone: usize, at: Vec3, goal: Vec3) {
        let globals = self.globals(pose);
        let origin = globals[bone].point(Vec3::ZERO);
        self.turn(pose, &globals, bone, at - origin, goal - origin);
    }

    /// Turns `bone` so that the direction `from`, in the model's space, goes to `to`.
    fn turn(&self, pose: &mut Pose, globals: &[Matrix], bone: usize, from: Vec3, to: Vec3) {
        // A node that glTF places with a matrix doesn't move.
        if self.nodes[bone].matrix.is_some() {
            return;
        }
        let parent = self.nodes[bone].parent.map(|p| globals[p].inverse());
        let local = |v: Vec3| match parent {
            Some(Some(inverse)) => Some(inverse.vector(v)),
            Some(None) => None,
            None => Some(v),
        };
        let (Some(from), Some(to)) = (local(from), local(to)) else {
            return;
        };
        if let (Some(from), Some(to)) = (from.normalized(), to.normalized()) {
            let rotation = &mut pose.locals[bone].rotation;
            *rotation = (arc(from, to) * *rotation).normalized();
        }
    }

    /// How many ancestors `bone` has.
    fn depth(&self, bone: usize) -> usize {
        std::iter::successors(self.nodes[bone].parent, |&n| self.nodes[n].parent).count()
    }
}

/// The markers of `clip`, or none.
fn markers(model: &Model, clip: Option<usize>) -> &[Marker] {
    clip.and_then(|c| model.clips.get(c))
        .map_or(&[], |c| &c.markers)
}

/// The length of `clip`, and whether it loops.
fn timing(model: &Model, clip: Option<usize>) -> (f32, bool) {
    match clip.and_then(|c| model.clips.get(c).map(|clip| (c, clip))) {
        Some((c, clip)) => (clip.seconds, model.loops(c)),
        None => (0.0, false),
    }
}

/// How much the IK moves `marker` at `seconds`: all of the way inside a window, and less and less
/// for [`FADE`] after it. A reaching marker also comes in over [`FADE`] before its window.
fn weight(marker: &Marker, seconds: f32, length: f32, loops: bool) -> f32 {
    if marker.inside(seconds) {
        return 1.0;
    }
    // Seconds from `a` on to `b`, across the seam of a loop.
    let gap = |a: f32, b: f32| {
        if b >= a {
            b - a
        } else if loops {
            b + length - a
        } else {
            f32::INFINITY
        }
    };
    let reaches = matches!(marker.constraint, Constraint::Reach { .. });
    let mut weight: f32 = 0.0;
    for &[from, to] in &marker.windows {
        weight = max(weight, 1.0 - gap(to, seconds) / FADE);
        if reaches {
            weight = max(weight, 1.0 - gap(seconds, from) / FADE);
        }
    }
    clamp(weight, 0.0, 1.0)
}

/// The shortest turn from one direction of length one to another.
fn arc(from: Vec3, to: Vec3) -> Quat {
    let dot = from.dot(to);
    if dot < -0.999_999 {
        let axis = square_to(from);
        return Quat {
            x: axis.x,
            y: axis.y,
            z: axis.z,
            w: 0.0,
        };
    }
    let axis = from.cross(to);
    Quat {
        x: axis.x,
        y: axis.y,
        z: axis.z,
        w: 1.0 + dot,
    }
    .normalized()
}

/// A direction square to `v`, which has length one.
fn square_to(v: Vec3) -> Vec3 {
    let other = if v.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    v.cross(other).normalized().unwrap_or(Vec3::Z)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Channel, Clip, Interpolation, Kind, Node, Part, Path, Play, Textures, Trs};
    use std::sync::Arc;

    const HIPS: usize = 0;
    const KNEE: usize = 2;
    const ANKLE: usize = 3;
    const TOES: usize = 4;

    /// A left leg under hips 0.9 high, bent with the knee 10 cm forward: thigh and shin 0.45 long,
    /// so the ankle reaches 0.9 from the hip. In the clip `cast` of two seconds the hips go 15 cm
    /// forward in the first second, and the foot with them.
    fn leg() -> Model {
        let node = |name: &str, parent, at: [f32; 3]| Node {
            name: Some(name.into()),
            parent,
            rest: Trs {
                translation: Vec3::new(at[0], at[1], at[2]),
                rotation: Quat::IDENTITY,
                scale: Vec3::new(1.0, 1.0, 1.0),
            },
            matrix: None,
        };
        let hips = Channel {
            node: HIPS,
            path: Path::Translation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 1.0, 2.0],
            values: vec![
                [0.0, 0.9, 0.0, 0.0],
                [0.0, 0.9, 0.15, 0.0],
                [0.0, 0.9, 0.15, 0.0],
            ],
        };
        Model {
            nodes: vec![
                node("Hips", None, [0.0, 0.9, 0.0]),
                node("LeftUpperLeg", Some(0), [0.1, 0.0, 0.0]),
                node("LeftLowerLeg", Some(1), [0.0, -0.44, 0.1]),
                node("LeftFoot", Some(2), [0.0, -0.44, -0.1]),
                node("LeftToes", Some(3), [0.0, -0.02, 0.12]),
            ],
            order: vec![0, 1, 2, 3, 4],
            skins: vec![],
            parts: vec![Part {
                node: 0,
                skin: None,
                positions: vec![Vec3::ZERO, Vec3::new(0.0, 1.7, 0.0), Vec3::X],
                normals: vec![Vec3::Z; 3],
                joints: vec![],
                weights: vec![],
                indices: Arc::from([0, 1, 2]),
                color: [0; 3],
                roughness: 1.0,
                metalness: 1.0,
                uvs: Arc::from([]),
                textures: Textures::default(),
            }],
            clips: vec![Clip {
                name: "cast".into(),
                seconds: 2.0,
                channels: vec![hips],
                markers: vec![],
            }],
        }
    }

    /// The leg with the markers of `sidecar`, and none of its own.
    fn marked(sidecar: &str) -> Model {
        let mut model = leg();
        model.mark(0, Some(sidecar)).unwrap();
        let named: Vec<&str> = sidecar.split("\"name\": \"").skip(1).collect();
        model.clips[0].markers.retain(|m| {
            named
                .iter()
                .any(|n| n.starts_with(&format!("{}\"", m.name)))
        });
        model
    }

    const ANKLE_HELD: &str = r#"{ "markers": [
        { "name": "LeftFoot", "bone": "LeftFoot", "constraint": { "kind": "planted" },
          "windows": [[0, 1]] } ] }"#;

    fn by(model: &Model, play: &Play) -> Vec<(String, f32)> {
        let misses = model.measure(0, play);
        misses.into_iter().map(|m| (m.marker, m.by)).collect()
    }

    fn still(ik: bool) -> Play<'static> {
        Play {
            rate: 1.0,
            speed: 0.0,
            scale: 1.0,
            targets: &[],
            ik,
        }
    }

    #[test]
    fn a_planted_foot_stays_where_it_touched_the_floor() {
        let model = marked(ANKLE_HELD);
        let raw = by(&model, &still(false));
        assert!((raw[0].1 - 0.15).abs() < 1e-4, "{raw:?}");
        let held = by(&model, &still(true));
        assert!(held[0].1 < 1e-4, "{held:?}");
        // Also while the character goes back and the clip plays at another rate, in metres: the
        // foot slides 7.5 cm without the IK.
        let going = |ik| Play {
            rate: 2.0,
            speed: -0.3,
            scale: 2.0,
            ..still(ik)
        };
        let raw = by(&model, &going(false));
        assert!((raw[0].1 - 0.15).abs() < 1e-3, "{raw:?}");
        assert!(
            by(&model, &going(true))[0].1 < 1e-3,
            "{:?}",
            by(&model, &going(true))
        );
    }

    #[test]
    fn the_knee_stays_on_the_side_where_the_clip_bends_it() {
        let model = marked(ANKLE_HELD);
        let mut ik = Ik::default();
        let place = Matrix::IDENTITY;
        ik.update(&model, Some(0), 0.0, &place);
        let pose = ik.pose(&model, Some(0), 1.0, &place, &[]);
        let g = model.globals(&pose);
        let (hip, knee, ankle) = (
            g[1].point(Vec3::ZERO),
            g[KNEE].point(Vec3::ZERO),
            g[ANKLE].point(Vec3::ZERO),
        );
        // The ankle is back where it was, 15 cm behind the hips now.
        assert!(
            (ankle - Vec3::new(0.1, 0.02, 0.0)).length() < 1e-4,
            "{ankle:?}"
        );
        // The bones keep their lengths, and the knee bends forward in the plane of the leg.
        let thigh = Vec3::new(0.0, -0.44, 0.1).length();
        assert!(((knee - hip).length() - thigh).abs() < 1e-4);
        assert!(((ankle - knee).length() - thigh).abs() < 1e-4);
        assert!((knee.x - 0.1).abs() < 1e-4, "{knee:?}");
        let line =
            hip + (ankle - hip) * ((knee - hip).dot(ankle - hip) / (ankle - hip).length_squared());
        assert!(knee.z > line.z + 0.01, "{knee:?} {line:?}");
    }

    #[test]
    fn a_foot_out_of_reach_goes_as_far_as_the_leg() {
        let model = marked(ANKLE_HELD);
        let mut ik = Ik::default();
        // The hips rise 20 cm after the foot is pinned: the leg goes straight under them.
        let up = Matrix::from_trs(Vec3::Y * 0.2, Quat::IDENTITY, Vec3::new(1.0, 1.0, 1.0));
        ik.update(&model, Some(0), 0.0, &Matrix::IDENTITY);
        let pose = ik.pose(&model, Some(0), 0.0, &up, &[]);
        let g = model.globals(&pose);
        let (hip, ankle) = (g[1].point(Vec3::ZERO), g[ANKLE].point(Vec3::ZERO));
        let reach = 2.0 * Vec3::new(0.0, -0.44, 0.1).length();
        assert!(((ankle - hip).length() - reach).abs() < 1e-4);
        // Straight down, towards where it was pinned.
        let pin = Vec3::new(0.1, 0.02 - 0.2, 0.0);
        assert!(
            (ankle - hip)
                .normalized()
                .unwrap()
                .dot((pin - hip).normalized().unwrap())
                > 0.9999
        );
    }

    #[test]
    fn the_toes_turn_the_foot_and_leave_the_ankle_where_it_is() {
        let both = r#"{ "markers": [
            { "name": "LeftFoot", "bone": "LeftFoot", "constraint": { "kind": "planted" },
              "windows": [[0, 1]] },
            { "name": "LeftToes", "bone": "LeftToes", "constraint": { "kind": "planted" },
              "windows": [[0, 1]] } ] }"#;
        let mut model = marked(both);
        // The foot turns as the hips go, so that the toes go another way than the ankle.
        model.clips[0].channels.push(Channel {
            node: ANKLE,
            path: Path::Rotation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 1.0],
            values: [0.0, 0.4]
                .map(|a| {
                    let q = Quat::from_axis_angle(Vec3::X, a);
                    [q.x, q.y, q.z, q.w]
                })
                .to_vec(),
        });
        let raw = by(&model, &still(false));
        assert!(raw.iter().all(|(_, by)| *by > 0.1), "{raw:?}");
        let held = by(&model, &still(true));
        assert!(held.iter().all(|(_, by)| *by < 1e-4), "{held:?}");
        // The toes alone are held by the whole leg.
        model.clips[0].markers.remove(0);
        let toes = by(&model, &still(true));
        assert!(toes[0].1 < 1e-4, "{toes:?}");
    }

    #[test]
    fn the_leg_takes_the_toes_over_from_the_ankle_without_a_jump() {
        let mut model = marked(
            r#"{ "markers": [
                { "name": "LeftFoot", "bone": "LeftFoot", "constraint": { "kind": "planted" },
                  "windows": [[0, 0.5]] },
                { "name": "LeftToes", "bone": "LeftToes", "constraint": { "kind": "planted" },
                  "windows": [[0, 0.75]] } ] }"#,
        );
        // The heel lifts as the hips go.
        model.clips[0].channels.push(Channel {
            node: ANKLE,
            path: Path::Rotation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 1.0],
            values: [0.0, 0.5]
                .map(|a| {
                    let q = Quat::from_axis_angle(Vec3::X, a);
                    [q.x, q.y, q.z, q.w]
                })
                .to_vec(),
        });
        let mut ik = Ik::default();
        let place = Matrix::IDENTITY;
        let mut before = None;
        let mut worst: f32 = 0.0;
        for k in 0..=240u16 {
            let s = f32::from(k) / 240.0;
            ik.update(&model, Some(0), s, &place);
            let g = model.globals(&ik.pose(&model, Some(0), s, &place, &[]));
            let now = [ANKLE, TOES].map(|b| g[b].point(Vec3::ZERO));
            if let Some(before) = before {
                for (a, b) in now.iter().zip(before) {
                    worst = worst.max((*a - b).length());
                }
            }
            before = Some(now);
        }
        // The ankle lets go over a tenth of a second, at most 9 mm in a frame of 1/240 s. If the
        // leg took the toes over at once, the ankle would jump 6 cm.
        assert!(worst < 0.01, "{worst}");
        let toes = by(&model, &still(true));
        assert!(toes[1].1 < 1e-4, "{toes:?}");
    }

    #[test]
    fn a_foot_lets_go_over_a_fade_after_its_window() {
        let model = marked(ANKLE_HELD);
        let mut ik = Ik::default();
        let place = Matrix::IDENTITY;
        let ankle = |ik: &mut Ik, s: f32| {
            ik.update(&model, Some(0), s, &place);
            model.globals(&ik.pose(&model, Some(0), s, &place, &[]))[ANKLE].point(Vec3::ZERO)
        };
        let raw = |s| model.globals(&model.pose(Some(0), s))[ANKLE].point(Vec3::ZERO);
        // Frames of 1/240 s. Without the fade the foot would jump 15 cm after its window.
        let mut before = ankle(&mut ik, 0.0);
        let mut worst: f32 = 0.0;
        for k in 1..=480u16 {
            let s = f32::from(k) / 240.0;
            let now = ankle(&mut ik, s);
            worst = worst.max((now - before).length());
            before = now;
        }
        let pop = (raw(1.0) - raw(0.0)).length();
        assert!(pop > 0.14, "{pop}");
        assert!(worst < pop / 20.0, "{worst}");
        // After the fade it is the clip's own pose, and nothing is held.
        assert_eq!(ankle(&mut ik, 1.0 + FADE + 0.01), raw(1.0 + FADE + 0.01));
        assert!(ik.pins.iter().all(Option::is_none), "{:?}", ik.pins);
    }

    #[test]
    fn a_new_window_pins_again_and_a_new_clip_lets_go() {
        let model = marked(
            r#"{ "markers": [{ "name": "LeftFoot", "bone": "LeftFoot",
                "constraint": { "kind": "planted" }, "windows": [[0, 0.5], [0.55, 1]] }] }"#,
        );
        let mut ik = Ik::default();
        let place = Matrix::IDENTITY;
        ik.update(&model, Some(0), 0.0, &place);
        ik.update(&model, Some(0), 0.52, &place);
        ik.update(&model, Some(0), 0.6, &place);
        // Pinned where it was at 0.6, while the hips went 9 cm.
        let pin = ik.pins[0].unwrap().0;
        assert!((pin.z - 0.09).abs() < 1e-4, "{pin:?}");
        ik.update(&model, None, 0.6, &place);
        assert!(ik.pins.is_empty());
    }

    #[test]
    fn a_hand_reaches_its_target_when_it_can() {
        let reach = r#"{ "markers": [
            { "name": "hand", "bone": "LeftFoot",
              "constraint": { "kind": "reach", "target": "ball", "within": 0.01 },
              "windows": [[1.2, 1.4]] } ] }"#;
        let model = marked(reach);
        let near = [("ball", Vec3::new(0.3, 0.35, 0.35))];
        let far = [("ball", Vec3::new(0.1, -2.0, 0.15))];
        let miss = |targets, ik| {
            by(
                &model,
                &Play {
                    targets,
                    ..still(ik)
                },
            )[0]
            .1
        };
        assert!(miss(&near, false) > 0.3);
        assert_eq!(miss(&near, true), 0.0);
        // Two metres below: the leg goes straight down, and misses by the rest.
        let rest = 0.9 + 2.0 - 2.0 * Vec3::new(0.0, -0.44, 0.1).length() - 0.01;
        assert!(
            (miss(&far, true) - rest).abs() < 1e-3,
            "{}",
            miss(&far, true)
        );
        // A reaching hand comes in before its window and lets go after, as a foot does.
        let hand = &model.clips[0].markers[0];
        assert_eq!(hand.constraint.kind(), Kind::Reach);
        let w = |s| weight(hand, s, 2.0, false);
        let got = [w(1.1), w(1.15), w(1.3), w(1.45), w(1.5)];
        for (got, want) in got.iter().zip([0.0, 0.5, 1.0, 0.5, 0.0]) {
            assert!((got - want).abs() < 1e-5, "{got:?}");
        }
    }

    #[test]
    fn a_planted_foot_fades_across_the_seam_of_a_loop() {
        let marker = Marker {
            name: "a".into(),
            bone: ANKLE,
            offset: Vec3::ZERO,
            constraint: Constraint::Planted,
            windows: vec![[1.0, 1.95]],
        };
        assert!((weight(&marker, 0.0, 2.0, true) - 0.5).abs() < 1e-4);
        assert_eq!(weight(&marker, 0.0, 2.0, false), 0.0);
        // A planted marker doesn't come in before its window: it is pinned where it lands.
        assert_eq!(weight(&marker, 0.95, 2.0, true), 0.0);
    }

    /// The hip, the knee and the ankle of the leg after its ankle is moved to `goal`.
    fn reach_with_the_ankle(goal: Vec3) -> [Vec3; 3] {
        let model = leg();
        let mut pose = model.pose(Some(0), 0.0);
        let ankle = Marker {
            name: "a".into(),
            bone: ANKLE,
            offset: Vec3::ZERO,
            constraint: Constraint::Planted,
            windows: vec![],
        };
        model.two_bone(&mut pose, [1, KNEE], &ankle, goal);
        let g = model.globals(&pose);
        [1, KNEE, ANKLE].map(|b| g[b].point(Vec3::ZERO))
    }

    #[test]
    fn the_knee_keeps_its_side_when_the_goal_crosses_the_thigh() {
        // The clip bends the knee forward, about +x. Goals ahead of the thigh's line, on it and
        // behind it: the leg swings, and the knee never bends the other way.
        for goal in [
            Vec3::new(0.1, 0.5, 0.6),
            Vec3::new(0.1, 0.9 - 0.44 * 1.5, 0.1 * 1.5),
            Vec3::new(0.1, 0.3, -0.3),
        ] {
            let [hip, knee, ankle] = reach_with_the_ankle(goal);
            assert!((ankle - goal).length() < 1e-4, "{ankle:?} {goal:?}");
            let bend = (knee - hip).cross(ankle - knee);
            assert!(bend.x > 0.01, "{goal:?}: {bend:?}");
            assert!(
                bend.y.abs() < 1e-4 && bend.z.abs() < 1e-4,
                "{goal:?}: {bend:?}"
            );
        }
    }

    #[test]
    fn a_nearly_straight_leg_keeps_the_knee_on_one_side() {
        // The clip holds the leg straight, give or take a nudge of the knee forward or back far
        // smaller than any bend it means. The knee must not jump across the goal's line.
        let reach = |nudge: f32| {
            let model = leg();
            let mut pose = model.pose(Some(0), 0.0);
            pose.locals[KNEE].translation = Vec3::new(0.0, -0.45, nudge);
            pose.locals[ANKLE].translation = Vec3::new(0.0, -0.45, -nudge);
            let ankle = Marker {
                name: "a".into(),
                bone: ANKLE,
                offset: Vec3::ZERO,
                constraint: Constraint::Planted,
                windows: vec![],
            };
            let goal = Vec3::new(0.1, 0.3, 0.2);
            model.two_bone(&mut pose, [1, KNEE], &ankle, goal);
            let g = model.globals(&pose);
            assert!((g[ANKLE].point(Vec3::ZERO) - goal).length() < 1e-4);
            g[KNEE].point(Vec3::ZERO)
        };
        let straight = reach(0.0);
        for nudge in [1e-5, -1e-5, 1e-4, -1e-4] {
            let knee = reach(nudge);
            assert!(
                (knee - straight).length() < 1e-3,
                "{nudge}: {knee:?} {straight:?}"
            );
        }
    }

    #[test]
    fn a_goal_at_the_root_folds_the_limb() {
        let [hip, knee, ankle] = reach_with_the_ankle(Vec3::new(0.1, 0.9, 0.0));
        // Thigh and shin have one length, so the ankle comes all the way up.
        assert!((ankle - hip).length() < 1e-3, "{hip:?} {ankle:?}");
        let thigh = Vec3::new(0.0, -0.44, 0.1).length();
        assert!(((knee - hip).length() - thigh).abs() < 1e-4, "{knee:?}");
        assert!(((ankle - knee).length() - thigh).abs() < 1e-3, "{knee:?}");
    }

    #[test]
    fn a_limb_without_length_stays_as_it_is() {
        // The knee itself as the marker of the thigh and the knee: the lower bone has no length.
        let model = leg();
        let mut pose = model.pose(Some(0), 0.0);
        let before = pose.clone();
        let knee = Marker {
            name: "k".into(),
            bone: KNEE,
            offset: Vec3::ZERO,
            constraint: Constraint::Planted,
            windows: vec![],
        };
        model.two_bone(&mut pose, [1, KNEE], &knee, Vec3::new(0.5, 0.5, 0.5));
        assert_eq!(pose, before);
    }

    #[test]
    fn the_limb_of_the_toes_skips_the_foot() {
        let model = leg();
        assert_eq!(model.limb(TOES), Some([1, 2]));
        assert_eq!(model.limb(ANKLE), Some([1, 2]));
        assert_eq!(model.limb(KNEE), Some([0, 1]));
        assert_eq!(model.limb(1), None);
    }
}
