//! Markers: named points on bones that a clip promises something about in some of its time.
//!
//! A [`Marker`] is a bone, or a point beside it, with a [`Constraint`] in time windows of the clip.
//! The feet are `planted` while they bear weight, a hand `reach`es a target that the game gives, the
//! head `look`s at one. [`Model::mark`] finds the planted windows of the feet from the clip itself,
//! and a small file beside the clip can add markers or change them.
//!
//! The same markers serve the picture and the gates. The picture plays a walk at the rate that keeps
//! its planted feet still on the floor ([`Model::stride_speed`]), and [`Model::measure`] plays any
//! clip at the game's speed and targets and says how far each marker misses its constraint.

use crate::{CLIPS, Clips, Error, Ik, Matrix, Model};
use kepler_math::{
    Quat, Vec3,
    f32::{max, min},
};
use serde::Deserialize;

/// A point on a bone, and what the clip promises about it in some of its time.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub name: String,
    /// A node.
    pub bone: usize,
    /// From the bone, in its space.
    pub offset: Vec3,
    pub constraint: Constraint,
    /// Seconds of the clip, from and to. In a clip that loops, a window that ends before it starts
    /// goes across the end into the start: a step that the loop's seam cuts.
    pub windows: Vec<[f32; 2]>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Constraint {
    /// It stays where it is in the world during each window.
    Planted,
    /// At some time in each window it comes within `within` metres of the game's target `target`.
    Reach { target: String, within: f32 },
    /// During each window its `axis`, in the bone's space, points at the game's target `target`.
    Look { target: String, axis: Vec3 },
    /// On the knee or elbow bone of a limb, away from the bone: during each window, the knee or
    /// elbow faces this point as the clip moves it, whatever side of the goal's line the clip
    /// bends the limb to. It keeps a nearly straight limb from flipping. It promises nothing that
    /// [`Model::measure`] could miss.
    Pole,
}

/// A [`Constraint`] without its numbers, to name it and to find its limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Planted,
    Reach,
    Look,
    Pole,
}

impl Constraint {
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Self::Planted => Kind::Planted,
            Self::Reach { .. } => Kind::Reach,
            Self::Look { .. } => Kind::Look,
            Self::Pole => Kind::Pole,
        }
    }
}

impl Kind {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Planted => "planted",
            Self::Reach => "reach",
            Self::Look => "look",
            Self::Pole => "pole",
        }
    }

    /// The most that a marker may miss by, in [`Kind::unit`]s.
    ///
    /// - A planted foot may move 5 cm in one window, along the floor or up. A step of a walk takes about half a second,
    ///   so that is 10 cm/s at most, about a fifteenth of a slow walk. Less than that doesn't show
    ///   at the distance of arena's camera. The walk of demo 2 slid more than a metre.
    /// - A hand may miss its target by 5 cm, about half the width of a hand.
    /// - A head may look 10° away, which the eye doesn't see on a character that turns.
    /// - A pole has no limit: [`Model::measure`] never gives one a miss.
    #[must_use]
    pub fn limit(self) -> f32 {
        match self {
            Self::Planted | Self::Reach => 0.05,
            Self::Look => 10.0,
            Self::Pole => f32::INFINITY,
        }
    }

    #[must_use]
    pub fn unit(self) -> &'static str {
        match self {
            Self::Planted | Self::Reach | Self::Pole => "m",
            Self::Look => "deg",
        }
    }
}

/// The bones that bear weight in a step: the ankle, then the toes when the heel lifts. These are the
/// names of a Unity humanoid, and of Mixamo for the toes.
pub const FEET: [&str; 6] = [
    "LeftFoot",
    "RightFoot",
    "LeftToes",
    "RightToes",
    "LeftToeBase",
    "RightToeBase",
];

/// A foot can be planted while it is at most this part of the model's height above the lowest it
/// gets in the clip: 3.4 cm for a character of 1.7 m.
const NEAR_FLOOR: f32 = 0.02;
/// A foot is planted while it also goes with the floor of the clip, at most this part of the
/// model's height in a second away from it: 25 cm/s for a character of 1.7 m. A clip that walks in
/// place moves its floor back under the feet, so the floor's speed is that of most feet near it.
const WITH_FLOOR: f32 = 0.08;
/// Or at most this part of the floor's own speed. A run lands and pushes off, so its planted foot
/// goes from 3 to 4.5 m/s in one step, far more than [`WITH_FLOOR`].
const WITH_FAST_FLOOR: f32 = 0.25;
/// A planted window lasts at least this many seconds of the clip. Shorter ones are a foot that only
/// brushes the floor.
const SHORTEST: f32 = 0.08;
/// Samples of a clip in each of its seconds.
const SAMPLES: f32 = 240.0;

/// How a clip plays for [`Model::measure`]: the character starts at the origin, faces +Z and goes
/// that way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Play<'a> {
    /// Seconds of the clip in each second of the game.
    pub rate: f32,
    /// Metres in a second.
    pub speed: f32,
    /// Metres for each unit of the model.
    pub scale: f32,
    /// Where each target is, in metres.
    pub targets: &'a [(&'a str, Vec3)],
    /// Through the [`Ik`] of the picture, which holds planted markers and reaches for targets.
    pub ik: bool,
}

/// How far one marker misses its constraint, in [`Kind::unit`]s, at worst over its windows. A target
/// that the game doesn't give misses by infinity.
#[derive(Clone, Debug, PartialEq)]
pub struct Miss {
    pub marker: String,
    pub kind: Kind,
    pub by: f32,
}

impl Miss {
    #[must_use]
    pub fn is_within_limit(&self) -> bool {
        self.by <= self.kind.limit()
    }
}

impl Model {
    /// The nodes named as one of [`FEET`], without regard to case, also after the last `:` or `|`
    /// as in `mixamorig:LeftFoot`.
    #[must_use]
    pub fn feet(&self) -> Vec<usize> {
        let names = self.nodes.iter().map(|n| n.name.as_deref());
        names
            .enumerate()
            .filter_map(|(i, name)| name.is_some_and(is_foot).then_some(i))
            .collect()
    }

    /// Gives clip `clip` its markers: the planted windows of the feet, then the changes of
    /// `sidecar`, the text of a file beside the clip.
    ///
    /// The file lists markers by name. One with a name that the clip has changes the fields it
    /// gives, and with no windows it goes. A new one gives them all:
    ///
    /// ```json
    /// { "markers": [
    ///   { "name": "RightHand", "bone": "RightHand", "offset": [0, 0, 0.08],
    ///     "constraint": { "kind": "reach", "target": "foe", "within": 0.1 },
    ///     "windows": [[0.4, 0.6]] },
    ///   { "name": "LeftToes", "windows": [] },
    ///   { "name": "LeftKnee", "bone": "LeftLowerLeg", "offset": [0, 0, 0.5],
    ///     "constraint": { "kind": "pole" }, "windows": [[0, 1.2]] }
    /// ] }
    /// ```
    ///
    /// A `pole` sits on the bone of a knee or an elbow, the lower bone of a limb, with an offset
    /// away from the bone: here half a metre in front of the knee. While it counts, the IK puts the
    /// knee on the side of that point, so a nearly straight leg can't flip. See [`Constraint::Pole`].
    ///
    /// Each window goes from a time of the clip to the same or a later one. In a clip that loops, it
    /// may also end before it starts, and then goes across the seam: see [`Marker::windows`].
    ///
    /// # Errors
    /// If `sidecar` isn't such a file, names a bone that the model doesn't have, or has a window
    /// that goes past the clip, or ends before it starts in a clip that doesn't loop.
    pub fn mark(&mut self, clip: usize, sidecar: Option<&str>) -> Result<(), Error> {
        let mut markers = self.planted(clip);
        if let Some(text) = sidecar {
            let file: Sidecar =
                serde_json::from_str(text).map_err(|e| Error(format!("markers: {e}")))?;
            let length = self.clips.get(clip).map_or(0.0, |c| c.seconds);
            let loops = self.loops(clip);
            for entry in file.markers {
                self.change(&mut markers, entry, length, loops)?;
            }
        }
        if let Some(c) = self.clips.get_mut(clip) {
            c.markers = markers;
        }
        Ok(())
    }

    /// Whether the picture plays clip `clip` again and again: as one of the [`Doing`]s that loop,
    /// by the names of [`CLIPS`].
    ///
    /// [`Doing`]: crate::Doing
    #[must_use]
    pub fn loops(&self, clip: usize) -> bool {
        let clips = Clips::new(self);
        CLIPS
            .iter()
            .any(|&(doing, _)| doing.loops() && clips.get(doing) == Some(clip))
    }

    fn change(
        &self,
        markers: &mut Vec<Marker>,
        entry: Entry,
        length: f32,
        loops: bool,
    ) -> Result<(), Error> {
        for &[from, to] in entry.windows.iter().flatten() {
            let window = |why| Error(format!("markers: {}: [{from}, {to}] {why}", entry.name));
            // Both ends: a window across the seam has `from > to`, so neither bounds the other.
            let inside = |t: f32| (0.0..=length).contains(&t);
            if !(inside(from) && inside(to)) {
                return Err(window(format!("isn't in the clip of {length} s")));
            }
            if from > to && !loops {
                return Err(window(
                    "ends before it starts, and the clip doesn't loop".into(),
                ));
            }
        }
        let bone = match &entry.bone {
            Some(name) => Some(
                self.nodes
                    .iter()
                    .position(|n| n.name.as_deref() == Some(name))
                    .ok_or_else(|| Error(format!("markers: no bone {name}")))?,
            ),
            None => None,
        };
        let offset = entry.offset.map(|[x, y, z]| Vec3::new(x, y, z));
        let constraint = entry.constraint.map(|c| match c {
            ConstraintText::Planted => Constraint::Planted,
            ConstraintText::Reach { target, within } => Constraint::Reach { target, within },
            ConstraintText::Look {
                target,
                axis: [x, y, z],
            } => Constraint::Look {
                target,
                axis: Vec3::new(x, y, z),
            },
            ConstraintText::Pole => Constraint::Pole,
        });
        if let Some(i) = markers.iter().position(|m| m.name == entry.name) {
            let marker = &mut markers[i];
            marker.bone = bone.unwrap_or(marker.bone);
            marker.offset = offset.unwrap_or(marker.offset);
            marker.constraint = constraint.unwrap_or_else(|| marker.constraint.clone());
            if let Some(windows) = entry.windows {
                marker.windows = windows;
            }
            if marker.windows.is_empty() {
                markers.remove(i);
            }
            return Ok(());
        }
        let missing = |what| Error(format!("markers: {} needs {what}", entry.name));
        markers.push(Marker {
            bone: bone.ok_or_else(|| missing("a bone"))?,
            offset: offset.unwrap_or(Vec3::ZERO),
            constraint: constraint.ok_or_else(|| missing("a constraint"))?,
            windows: entry.windows.ok_or_else(|| missing("windows"))?,
            name: entry.name,
        });
        Ok(())
    }

    /// A planted marker for each foot that bears weight in clip `clip`, with the windows where it
    /// does: near the floor, and going with the floor of the clip. In a clip that loops, a step
    /// across the seam is one window; see [`Marker::windows`].
    #[must_use]
    pub fn planted(&self, clip: usize) -> Vec<Marker> {
        let feet = self.feet();
        let Some(samples) = self.samples(clip) else {
            return vec![];
        };
        if feet.is_empty() {
            return vec![];
        }
        let height = self.bounds().map_or(0.0, |(low, high)| high.y - low.y);
        let paths: Vec<Vec<Vec3>> = feet
            .iter()
            .map(|&foot| {
                let at = |s| self.globals(&self.pose(Some(clip), s))[foot].point(Vec3::ZERO);
                samples.times().map(at).collect()
            })
            .collect();
        let near: Vec<Vec<bool>> = paths
            .iter()
            .map(|path| {
                let lowest = path.iter().map(|p| p.y).fold(f32::INFINITY, min);
                path.iter()
                    .map(|p| p.y <= lowest + NEAR_FLOOR * height)
                    .collect()
            })
            .collect();
        let velocity = |path: &[Vec3], k: usize| flat(path[k + 1] - path[k]) * (1.0 / samples.step);
        // The floor goes at the middle velocity of the feet near it, on each axis.
        let mut xs = vec![];
        let mut zs = vec![];
        for (path, near) in paths.iter().zip(&near) {
            for k in 0..path.len() - 1 {
                if near[k] && near[k + 1] {
                    let v = velocity(path, k);
                    xs.push(v.x);
                    zs.push(v.z);
                }
            }
        }
        let floor = Vec3::new(middle(&mut xs), 0.0, middle(&mut zs));
        let within = (WITH_FLOOR * height).max(WITH_FAST_FLOOR * floor.length());
        let loops = self.loops(clip);
        let mut markers = vec![];
        for ((path, near), &foot) in paths.iter().zip(&near).zip(&feet) {
            // In samples.
            let mut spans = vec![];
            let mut from = None;
            for k in 0..path.len() {
                let planted = k + 1 < path.len()
                    && near[k]
                    && near[k + 1]
                    && (velocity(path, k) - floor).length() <= within;
                match (planted, from) {
                    (true, None) => from = Some(k),
                    (false, Some(f)) => {
                        from = None;
                        spans.push((f, k));
                    }
                    _ => {}
                }
            }
            #[allow(clippy::cast_precision_loss)] // Far fewer samples than 2^24.
            let seconds = |samples_in: usize| samples.step * samples_in as f32;
            // A loop's step may cross its end: a span at the start and one at the end are one.
            let end = path.len() - 1;
            let n = spans.len();
            if loops && n >= 2 && spans[0].0 == 0 && spans[n - 1].1 == end {
                let (first, last) = (spans.remove(0), spans.pop().expect("two or more"));
                // Counted on past the end, so that it ends after it starts.
                spans.push((last.0, first.1 + end));
            }
            let windows: Vec<[f32; 2]> = spans
                .iter()
                .filter(|&&(f, k)| seconds(k - f) >= SHORTEST)
                .map(|&(f, k)| [seconds(f), seconds(if k > end { k - end } else { k })])
                .collect();
            if !windows.is_empty() {
                markers.push(Marker {
                    name: self.nodes[foot].name.clone().unwrap_or_default(),
                    bone: foot,
                    offset: Vec3::ZERO,
                    constraint: Constraint::Planted,
                    windows,
                });
            }
        }
        markers
    }

    /// How fast the floor goes under the planted markers of clip `clip`, in units of the model for
    /// each second of the clip. A clip that walks in place goes as fast as this, the other way.
    /// `None` without planted markers, or if they don't move.
    #[must_use]
    pub fn stride_speed(&self, clip: usize) -> Option<f32> {
        let samples = self.samples(clip)?;
        let markers = &self.clips[clip].markers;
        let (mut went, mut seconds) = (0.0, 0.0);
        for marker in markers
            .iter()
            .filter(|m| m.constraint == Constraint::Planted)
        {
            let mut before: Option<Vec3> = None;
            for s in samples.times() {
                let now = marker.inside(s).then(|| self.marker_at(clip, marker, s));
                if let (Some(a), Some(b)) = (before, now) {
                    went += flat(b - a).length();
                    seconds += samples.step;
                }
                before = now;
            }
        }
        (seconds > 0.0 && went > 0.0).then(|| went / seconds)
    }

    /// Plays clip `clip` as `play` says, and says how far each of its markers misses its
    /// constraint: how far a planted one slides, how far a reaching one stays from its target, and
    /// how many degrees a looking one turns away from its target. A pole promises nothing to
    /// measure, so it has no miss.
    ///
    /// With [`Play::ik`] the clip goes through an [`Ik`], frame by frame, as in the picture. A loop
    /// plays three times and is measured the second time, so that what the IK holds across the
    /// seam is as in the picture too.
    #[must_use]
    pub fn measure(&self, clip: usize, play: &Play) -> Vec<Miss> {
        let Some(samples) = self.samples(clip) else {
            return vec![];
        };
        let length = self.clips[clip].seconds;
        let markers = &self.clips[clip].markers;
        // Each sample, and each end of a window exactly.
        let mut times: Vec<f32> = samples.times().collect();
        times.extend(markers.iter().flat_map(|m| m.windows.iter().flatten()));
        times.sort_by(f32::total_cmp);
        times.dedup();
        let loops = self.loops(clip);
        // The time that is measured, and the passes before and after it.
        let (passes, measured) = if loops { (3, 1) } else { (1, 0) };
        let mut ik = Ik::default();
        // For each frame: its pass, its time, and where each marker is and where its axis points.
        let mut frames = vec![];
        for pass in 0..passes {
            #[allow(clippy::cast_precision_loss)] // Three passes at most.
            let before = (pass as f32 - measured as f32) * length;
            for &s in &times {
                // The seconds of the game since the start of the measured pass.
                let went = before + s;
                let seconds = if play.rate > 0.0 {
                    went / play.rate
                } else {
                    0.0
                };
                let scale = Vec3::new(play.scale, play.scale, play.scale);
                let place =
                    Matrix::from_trs(Vec3::Z * (play.speed * seconds), Quat::IDENTITY, scale);
                let pose = if play.ik {
                    ik.update(self, Some(clip), s, &place, play.targets);
                    ik.pose(self, Some(clip), s, &place, play.targets)
                } else {
                    self.pose(Some(clip), s)
                };
                let globals = self.globals(&pose);
                let at: Vec<(Vec3, Vec3)> = markers
                    .iter()
                    .map(|m| {
                        let axis = match m.constraint {
                            Constraint::Look { axis, .. } => axis,
                            _ => Vec3::ZERO,
                        };
                        let bone = &globals[m.bone];
                        (place.point(bone.point(m.offset)), bone.vector(axis))
                    })
                    .collect();
                frames.push((pass, s, at));
            }
        }
        let target = |name: &str| {
            let mut targets = play.targets.iter();
            targets.find(|(n, _)| *n == name).map(|(_, at)| *at)
        };
        let mut misses = vec![];
        'markers: for (i, marker) in markers.iter().enumerate() {
            let mut worst: f32 = 0.0;
            for &[from, to] in &marker.windows {
                // Across the seam the clip starts again, and the game goes on.
                let inside = |&&(pass, s, _): &&(usize, f32, _)| {
                    if from <= to {
                        pass == measured && s >= from && s <= to
                    } else {
                        (pass == measured && s >= from) || (pass == measured + 1 && s <= to)
                    }
                };
                let at: Vec<(Vec3, Vec3)> = frames.iter().filter(inside).map(|f| f.2[i]).collect();
                let by = match &marker.constraint {
                    Constraint::Planted => match at.first() {
                        Some(&(start, _)) => {
                            at.iter().map(|&(p, _)| (p - start).length()).fold(0.0, max)
                        }
                        None => 0.0,
                    },
                    Constraint::Reach { target: t, within } => match target(t) {
                        Some(goal) => {
                            let nearest = at
                                .iter()
                                .map(|&(p, _)| (p - goal).length())
                                .fold(f32::INFINITY, min);
                            max(nearest - within, 0.0)
                        }
                        None => f32::INFINITY,
                    },
                    Constraint::Look { target: t, .. } => match target(t) {
                        Some(goal) => at
                            .iter()
                            .map(|&(p, aim)| degrees(aim, goal - p))
                            .fold(0.0, max),
                        None => f32::INFINITY,
                    },
                    Constraint::Pole => continue 'markers,
                };
                worst = max(worst, by);
            }
            misses.push(Miss {
                marker: marker.name.clone(),
                kind: marker.constraint.kind(),
                by: worst,
            });
        }
        misses
    }

    /// Where `marker` is in the model's space at `seconds` of clip `clip`.
    fn marker_at(&self, clip: usize, marker: &Marker, seconds: f32) -> Vec3 {
        self.globals(&self.pose(Some(clip), seconds))[marker.bone].point(marker.offset)
    }

    fn samples(&self, clip: usize) -> Option<Samples> {
        let length = self.clips.get(clip)?.seconds;
        if length <= 0.0 {
            return None;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // A clip of minutes.
        let count = kepler_math::f32::ceil(length * SAMPLES).max(1.0) as u32;
        #[allow(clippy::cast_precision_loss)] // Far fewer than 2^24.
        let step = length / count as f32;
        Some(Samples { step, count })
    }
}

impl Marker {
    /// Whether `seconds` of the clip are in one of its windows.
    #[must_use]
    pub fn inside(&self, seconds: f32) -> bool {
        self.windows.iter().any(|&[from, to]| {
            if from <= to {
                seconds >= from && seconds <= to
            } else {
                seconds >= from || seconds <= to
            }
        })
    }
}

/// Whether `name` is one of [`FEET`], as [`Model::feet`] says.
pub(crate) fn is_foot(name: &str) -> bool {
    let last = name.rsplit([':', '|']).next().unwrap_or(name);
    FEET.iter().any(|f| f.eq_ignore_ascii_case(last.trim()))
}

/// Evenly spaced times of a clip, from its start to its end.
#[derive(Clone, Copy)]
struct Samples {
    step: f32,
    count: u32,
}

impl Samples {
    #[allow(clippy::cast_precision_loss)] // Far fewer than 2^24.
    fn times(self) -> impl Iterator<Item = f32> {
        (0..=self.count).map(move |k| self.step * k as f32)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sidecar {
    markers: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    bone: Option<String>,
    offset: Option<[f32; 3]>,
    constraint: Option<ConstraintText>,
    windows: Option<Vec<[f32; 2]>>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum ConstraintText {
    Planted,
    Reach { target: String, within: f32 },
    Look { target: String, axis: [f32; 3] },
    Pole,
}

/// Along the floor only.
fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// The middle value, or 0 of none.
fn middle(values: &mut [f32]) -> f32 {
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

/// The angle between two directions, or 180° if either has no length.
fn degrees(a: Vec3, b: Vec3) -> f32 {
    match (a.normalized(), b.normalized()) {
        (Some(a), Some(b)) => {
            kepler_math::f32::acos(kepler_math::f32::clamp(a.dot(b), -1.0, 1.0)).to_degrees()
        }
        _ => 180.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Channel, Clip, Interpolation, Node, Part, Path, Textures, Trs};
    use kepler_math::Quat;
    use std::sync::Arc;

    /// Hips at the origin, 1.7 units tall, and a left foot that walks in place for two seconds: on
    /// the floor from +Z to -Z at one unit a second, then up and forward again.
    fn walker() -> Model {
        let rest = Trs {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::new(1.0, 1.0, 1.0),
        };
        let node = |name: &str, parent| Node {
            name: Some(name.into()),
            parent,
            rest,
            matrix: None,
            weights: vec![],
        };
        let step = Channel {
            node: 1,
            path: Path::Translation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 1.0, 1.5, 2.0],
            values: vec![
                [0.0, 0.0, 0.5, 0.0],
                [0.0, 0.0, -0.5, 0.0],
                [0.0, 0.3, 0.0, 0.0],
                [0.0, 0.0, 0.5, 0.0],
            ],
        };
        Model {
            nodes: vec![node("Hips", None), node("mixamorig:LeftFoot", Some(0))],
            order: vec![0, 1],
            skins: vec![],
            parts: vec![Part {
                node: 0,
                skin: None,
                positions: vec![Vec3::ZERO, Vec3::new(0.0, 1.7, 0.0), Vec3::X],
                normals: vec![Vec3::Z; 3],
                joints: vec![],
                weights: vec![],
                indices: Arc::from([0, 1, 2]),
                mode: crate::Mode::Triangles,
                color: [0; 3],
                opacity: 1.0,
                alpha: crate::Alpha::Opaque,
                double_sided: false,
                emissive: [0.0; 3],
                roughness: 1.0,
                metalness: 1.0,
                uvs: Arc::from([]),
                uvs1: Arc::from([]),
                colors: Arc::from([]),
                textures: Textures::default(),
                targets: vec![],
                flat: false,
            }],
            clips: vec![Clip {
                name: "walk".into(),
                seconds: 2.0,
                channels: vec![step],
                markers: vec![],
                morphs: vec![],
            }],
            cameras: vec![],
            lights: vec![],
        }
    }

    fn marked(sidecar: Option<&str>) -> Model {
        let mut model = walker();
        model.mark(0, sidecar).unwrap();
        model
    }

    fn play(rate: f32, speed: f32) -> Play<'static> {
        Play {
            rate,
            speed,
            scale: 1.0,
            targets: &[],
            ik: false,
        }
    }

    #[test]
    fn a_foot_is_planted_while_it_goes_with_the_floor() {
        let model = marked(None);
        let markers = &model.clips[0].markers;
        assert_eq!(markers.len(), 1);
        let foot = &markers[0];
        assert_eq!((foot.name.as_str(), foot.bone), ("mixamorig:LeftFoot", 1));
        assert_eq!(foot.constraint, Constraint::Planted);
        // Near the floor a little after a second too, but going forward then, against the floor.
        assert_eq!(foot.windows.len(), 1, "{:?}", foot.windows);
        let [from, to] = foot.windows[0];
        assert!(from < 0.01 && (to - 1.0).abs() < 0.01, "{from} {to}");
        let stride = model.stride_speed(0).unwrap();
        assert!((stride - 1.0).abs() < 1e-3, "{stride}");
    }

    #[test]
    fn a_planted_foot_stays_put_only_at_the_rate_of_the_stride() {
        let model = marked(None);
        let at = |rate, speed| model.measure(0, &play(rate, speed))[0].by;
        assert!(at(1.0, 1.0) < 1e-3);
        assert!(at(3.0, 3.0) < 1e-3);
        // Too slow for the speed: the foot goes forward 2 m in its window of a second.
        let slow = model.measure(0, &play(1.0, 3.0));
        assert!((slow[0].by - 2.0).abs() < 0.01, "{slow:?}");
        assert!(!slow[0].is_within_limit());
        // Standing still, an in-place walk slides back as far as its stride.
        assert!((at(1.0, 0.0) - 1.0).abs() < 0.01);
    }

    #[test]
    fn a_hand_reaches_and_a_head_looks_at_the_targets_of_the_game() {
        let sidecar = r#"{ "markers": [
            { "name": "hand", "bone": "Hips", "offset": [0, 1, 0],
              "constraint": { "kind": "reach", "target": "foe", "within": 0.1 },
              "windows": [[0, 0.5]] },
            { "name": "head", "bone": "Hips",
              "constraint": { "kind": "look", "target": "foe", "axis": [0, 0, 1] },
              "windows": [[0, 0.5]] }
        ] }"#;
        let model = marked(Some(sidecar));
        let by = |foe: Vec3| {
            let targets = [("foe", foe)];
            let misses = model.measure(
                0,
                &Play {
                    targets: &targets,
                    ..play(1.0, 1.0)
                },
            );
            let find = |name: &str| misses.iter().find(|m| m.marker == name).unwrap().clone();
            (find("hand"), find("head"))
        };
        // The hips go one unit a second along Z, so the hand passes this target at 0.25 s.
        let (hand, head) = by(Vec3::new(0.0, 1.0, 0.25));
        assert_eq!((hand.kind, hand.by), (Kind::Reach, 0.0));
        assert_eq!(head.kind, Kind::Look);
        assert!(head.by > 80.0, "{head:?}");
        // Far ahead: the hand gets to 1.5 m of it, and the head looks straight at it.
        let (hand, head) = by(Vec3::new(0.0, 0.0, 2.0));
        assert!(
            (hand.by - (1.5_f32.hypot(1.0) - 0.1)).abs() < 0.01,
            "{hand:?}"
        );
        assert!(head.by < 1e-3, "{head:?}");
        // Without a target the game doesn't give.
        let misses = model.measure(0, &play(1.0, 1.0));
        let no_target = misses.iter().filter(|m| m.kind != Kind::Planted);
        assert!(no_target.into_iter().all(|m| m.by == f32::INFINITY));
    }

    #[test]
    fn a_sidecar_changes_or_removes_markers() {
        let foot = "mixamorig:LeftFoot";
        let moved =
            format!(r#"{{ "markers": [{{ "name": "{foot}", "windows": [[0.2, 0.4]] }}] }}"#);
        let model = marked(Some(&moved));
        assert_eq!(model.clips[0].markers[0].windows, [[0.2, 0.4]]);
        assert_eq!(model.clips[0].markers[0].constraint, Constraint::Planted);
        let gone = format!(r#"{{ "markers": [{{ "name": "{foot}", "windows": [] }}] }}"#);
        assert!(marked(Some(&gone)).clips[0].markers.is_empty());
        let refused = |text: &str| walker().mark(0, Some(text)).unwrap_err().to_string();
        assert_eq!(
            refused(r#"{ "markers": [{ "name": "a", "bone": "Tail" }] }"#),
            "markers: no bone Tail"
        );
        assert_eq!(
            refused(r#"{ "markers": [{ "name": "a", "bone": "Hips", "windows": [] }] }"#),
            "markers: a needs a constraint"
        );
        assert!(refused(r#"{ "markers": [{ "name": "a", "colour": 1 }] }"#).contains("unknown"));
    }

    #[test]
    fn a_planted_foot_that_lifts_straight_up_misses() {
        let mut model = walker();
        // From a second to one and a half, the foot rises 0.3 without going along the floor.
        model.clips[0].channels[0].values[2] = [0.0, 0.3, -0.5, 0.0];
        let lift = r#"{ "markers": [{ "name": "lift", "bone": "mixamorig:LeftFoot",
            "constraint": { "kind": "planted" }, "windows": [[1.0, 1.5]] }] }"#;
        model.mark(0, Some(lift)).unwrap();
        let misses = model.measure(0, &play(1.0, 0.0));
        let lift = misses.iter().find(|m| m.marker == "lift").unwrap();
        assert!((lift.by - 0.3).abs() < 1e-4, "{lift:?}");
    }

    #[test]
    fn a_window_is_measured_to_its_exact_ends() {
        let foot = "mixamorig:LeftFoot";
        // The foot slides 2 m/s against the game at these speeds. The samples are 1/240 s apart,
        // so the first window has none inside, and the second ends between two.
        for [from, to] in [[0.5001, 0.5039], [0.0, 0.502]] {
            let sidecar = format!(
                r#"{{ "markers": [{{ "name": "{foot}", "windows": [[{from}, {to}]] }}] }}"#
            );
            let by = marked(Some(&sidecar)).measure(0, &play(1.0, 3.0))[0].by;
            assert!((by - 2.0 * (to - from)).abs() < 1e-4, "{from} {to}: {by}");
        }
    }

    #[test]
    fn a_window_that_is_reversed_or_outside_the_clip_is_refused() {
        let refused = |window: &str| {
            let text = format!(
                r#"{{ "markers": [{{ "name": "a", "bone": "Hips",
                    "constraint": {{ "kind": "planted" }}, "windows": [{window}] }}] }}"#
            );
            let mut cast = walker();
            cast.clips[0].name = "cast".into();
            cast.mark(0, Some(&text)).unwrap_err().to_string()
        };
        assert_eq!(
            refused("[0.6, 0.4]"),
            "markers: a: [0.6, 0.4] ends before it starts, and the clip doesn't loop"
        );
        assert_eq!(
            refused("[1.5, 2.5]"),
            "markers: a: [1.5, 2.5] isn't in the clip of 2 s"
        );
        assert_eq!(
            refused("[-0.1, 0.2]"),
            "markers: a: [-0.1, 0.2] isn't in the clip of 2 s"
        );
        // The whole clip, and a moment, are fine.
        let fine = |window: &str| {
            let text = format!(
                r#"{{ "markers": [{{ "name": "a", "bone": "Hips",
                    "constraint": {{ "kind": "planted" }}, "windows": [{window}] }}] }}"#
            );
            walker().mark(0, Some(&text))
        };
        assert!(fine("[0, 2]").is_ok());
        assert!(fine("[0.7, 0.7]").is_ok());
    }

    /// The walker's clip named `name`, with a foot that stands still for `stand` seconds at each
    /// end and lifts between. At the start it stands `jump` behind where it stands at the end.
    fn stands_at_the_seam(name: &str, stand: f32, jump: f32) -> Model {
        let mut model = walker();
        let clip = &mut model.clips[0];
        clip.name = name.into();
        let (down, up) = ([0.0, 0.0, 0.0, 0.0], [0.0, 0.3, 0.0, 0.0]);
        let behind = [0.0, 0.0, -jump, 0.0];
        clip.channels[0].times = vec![0.0, stand, stand + 0.02, 1.98 - stand, 2.0 - stand, 2.0];
        clip.channels[0].values = vec![behind, behind, up, up, down, down];
        model.mark(0, None).unwrap();
        model
    }

    #[test]
    fn a_step_across_the_seam_of_a_loop_is_one_window() {
        let model = stands_at_the_seam("walk", 0.5, 0.1);
        let foot = &model.clips[0].markers[0];
        assert_eq!(foot.windows.len(), 1, "{:?}", foot.windows);
        let [from, to] = foot.windows[0];
        assert!(
            (from - 1.5).abs() < 0.01 && (to - 0.5).abs() < 0.01,
            "{from} {to}"
        );
        assert!(foot.inside(1.9) && foot.inside(0.1) && !foot.inside(1.0));
        // Measured against where it stood before the seam, the jump shows.
        let by = model.measure(0, &play(1.0, 0.0))[0].by;
        assert!((by - 0.1).abs() < 1e-4, "{by}");
        // The game goes on across the seam: a second of it at 1 m/s, less the jump back.
        let by = model.measure(0, &play(1.0, 1.0))[0].by;
        assert!((by - 0.9).abs() < 0.01, "{by}");
    }

    #[test]
    fn only_a_loop_joins_short_contacts_at_its_seam() {
        // A twentieth of a second at each end: together long enough, each alone too short.
        let walk = stands_at_the_seam("walk", 0.05, 0.0);
        let windows = &walk.clips[0].markers[0].windows;
        assert_eq!(windows.len(), 1, "{windows:?}");
        assert!(windows[0][0] > windows[0][1], "{windows:?}");
        let cast = stands_at_the_seam("cast", 0.05, 0.0);
        assert!(
            cast.clips[0].markers.is_empty(),
            "{:?}",
            cast.clips[0].markers
        );
        // A one-shot with long contacts keeps them apart.
        let cast = stands_at_the_seam("cast", 0.5, 0.0);
        assert_eq!(cast.clips[0].markers[0].windows.len(), 2);
    }

    #[test]
    fn a_sidecar_window_across_the_seam_needs_a_loop() {
        let sidecar = r#"{ "markers": [{ "name": "a", "bone": "Hips",
            "constraint": { "kind": "planted" }, "windows": [[1.8, 0.2]] }] }"#;
        let mut walk = walker();
        walk.mark(0, Some(sidecar)).unwrap();
        let a = walk.clips[0]
            .markers
            .iter()
            .find(|m| m.name == "a")
            .unwrap();
        assert_eq!(a.windows, [[1.8, 0.2]]);
        // Across the seam, each end must still be in the clip.
        for (window, text) in [("[9.0, 0.2]", "[9, 0.2]"), ("[1.8, -0.2]", "[1.8, -0.2]")] {
            let out = sidecar.replace("[1.8, 0.2]", window);
            let length = walk.clips[0].seconds;
            assert_eq!(
                walk.mark(0, Some(&out)).unwrap_err().to_string(),
                format!("markers: a: {text} isn't in the clip of {length} s")
            );
        }
        let mut cast = walker();
        cast.clips[0].name = "cast".into();
        assert_eq!(
            cast.mark(0, Some(sidecar)).unwrap_err().to_string(),
            "markers: a: [1.8, 0.2] ends before it starts, and the clip doesn't loop"
        );
    }

    #[test]
    fn feet_are_found_by_name() {
        let mut model = walker();
        model.nodes[0].name = Some("Armature|RIGHTTOES".into());
        assert_eq!(model.feet(), [0, 1]);
    }
}
