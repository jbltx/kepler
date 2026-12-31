use crate::glb::flat_normals;
use crate::{Alpha, Channel, Interpolation, Matrix, Mode, Model, Morph, Part, Path, Textures};
use kepler_math::{Quat, Vec3};
use std::sync::Arc;

/// Where a node is relative to its parent: moved, turned and scaled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trs {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Trs {
    #[must_use]
    pub fn matrix(&self) -> Matrix {
        Matrix::from_trs(self.translation, self.rotation, self.scale)
    }
}

/// Every node of a model at one time of a clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    pub locals: Vec<Trs>,
    /// The weight of each morph target of each node's mesh, as [`Node::weights`](crate::Node).
    pub weights: Vec<Vec<f32>>,
}

/// A part of a model with its vertices where the morph targets and the joints put them, in the
/// model's space. The rest is as its [`Part`] has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Skinned {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub indices: Arc<[u32]>,
    pub mode: Mode,
    pub color: [u8; 3],
    pub opacity: f32,
    pub alpha: Alpha,
    pub double_sided: bool,
    pub emissive: [f32; 3],
    pub roughness: f32,
    pub metalness: f32,
    pub uvs: Arc<[[f32; 2]]>,
    pub uvs1: Arc<[[f32; 2]]>,
    pub colors: Arc<[[f32; 4]]>,
    pub textures: Textures,
}

impl Model {
    /// Every node where it is without a clip.
    #[must_use]
    pub fn rest(&self) -> Pose {
        Pose {
            locals: self.nodes.iter().map(|n| n.rest).collect(),
            weights: self.nodes.iter().map(|n| n.weights.clone()).collect(),
        }
    }

    /// The pose of `clip` at `seconds`. Before its first key a channel holds its first value, and
    /// after its last key its last one. Nodes that the clip doesn't move stay at rest. `None`, or a
    /// clip the model doesn't have, is the rest pose.
    #[must_use]
    pub fn pose(&self, clip: Option<usize>, seconds: f32) -> Pose {
        let mut pose = self.rest();
        let clip = clip.and_then(|c| self.clips.get(c));
        for morph in clip.into_iter().flat_map(|c| &c.morphs) {
            let weights = &mut pose.weights[morph.node];
            let values = sample_morph(morph, weights.len(), seconds);
            weights.copy_from_slice(&values);
        }
        for channel in clip.into_iter().flat_map(|c| &c.channels) {
            let v = sample(channel, seconds);
            let local = &mut pose.locals[channel.node];
            match channel.path {
                Path::Translation => local.translation = Vec3::new(v[0], v[1], v[2]),
                Path::Scale => local.scale = Vec3::new(v[0], v[1], v[2]),
                Path::Rotation => {
                    local.rotation = Quat {
                        x: v[0],
                        y: v[1],
                        z: v[2],
                        w: v[3],
                    }
                    .normalized();
                }
            }
        }
        pose
    }

    /// Where each node is in the model's space.
    #[must_use]
    pub fn globals(&self, pose: &Pose) -> Vec<Matrix> {
        let mut globals = vec![Matrix::IDENTITY; self.nodes.len()];
        for &i in &self.order {
            let node = &self.nodes[i];
            let local = node.matrix.unwrap_or_else(|| pose.locals[i].matrix());
            globals[i] = match node.parent {
                Some(parent) => globals[parent] * local,
                None => local,
            };
        }
        globals
    }

    /// What moves each part in `pose`, for a graphics card to move its vertices: the matrix of each
    /// joint, and its vertices with the morph targets added. [`Model::skin`] is the same on the
    /// processor.
    #[must_use]
    pub fn rig(&self, pose: &Pose) -> Vec<Rig> {
        let globals = self.globals(pose);
        self.parts
            .iter()
            .map(|part| Rig {
                matrices: match part.skin.and_then(|s| self.skins.get(s)) {
                    Some(s) => s
                        .joints
                        .iter()
                        .zip(&s.inverse_bind)
                        .map(|(&j, inverse)| globals[j] * *inverse)
                        .collect(),
                    None => vec![globals[part.node]],
                },
                morphed: morphed(part, pose.weights.get(part.node).map_or(&[], Vec::as_slice)),
            })
            .collect()
    }

    /// Every part with its vertices moved by the joints of `pose`: each vertex by the joint matrices
    /// of its four joints, mixed by their weights.
    #[must_use]
    pub fn skin(&self, pose: &Pose) -> Vec<Skinned> {
        self.parts
            .iter()
            .zip(self.rig(pose))
            .map(|(part, rig)| {
                let (base_positions, base_normals) = match &rig.morphed {
                    Some((p, n)) => (p.as_slice(), n.as_slice()),
                    None => (part.positions.as_slice(), part.normals.as_slice()),
                };
                let mut positions = Vec::with_capacity(part.positions.len());
                let mut normals = Vec::with_capacity(part.normals.len());
                for (v, (&p, &n)) in base_positions.iter().zip(base_normals).enumerate() {
                    let m = match part.skin {
                        Some(_) => {
                            let (js, ws) = (part.joints[v], part.weights[v]);
                            js.iter().zip(ws).fold(Matrix::ZERO, |m, (&j, w)| {
                                m.add_scaled(&rig.matrices[usize::from(j)], w)
                            })
                        }
                        None => rig.matrices[0],
                    };
                    positions.push(m.point(p));
                    normals.push(m.normal(n).normalized().unwrap_or(n));
                }
                Skinned {
                    positions,
                    normals,
                    ..part.unmoved()
                }
            })
            .collect()
    }
}

impl Part {
    /// As it is, with no vertices: what a [`Skinned`] takes from it besides them.
    #[must_use]
    pub fn unmoved(&self) -> Skinned {
        Skinned {
            positions: vec![],
            normals: vec![],
            indices: self.indices.clone(),
            mode: self.mode,
            color: self.color,
            opacity: self.opacity,
            alpha: self.alpha,
            double_sided: self.double_sided,
            emissive: self.emissive,
            roughness: self.roughness,
            metalness: self.metalness,
            uvs: self.uvs.clone(),
            uvs1: self.uvs1.clone(),
            colors: self.colors.clone(),
            textures: self.textures.clone(),
        }
    }
}

/// What moves a [`Part`] in a [`Pose`].
#[derive(Clone, Debug, PartialEq)]
pub struct Rig {
    /// From its positions to the model's space: one for each joint of its skin, or the matrix of
    /// its node alone without a skin.
    pub matrices: Vec<Matrix>,
    /// Its positions and normals with the morph targets of the pose added, or `None` if they add
    /// nothing.
    pub morphed: Option<(Vec<Vec3>, Vec<Vec3>)>,
}

/// The positions and normals of a part with its morph targets added by `weights`, or `None` if
/// none of them adds anything. A normal stays as it is where adding makes it nothing.
fn morphed(part: &Part, weights: &[f32]) -> Option<(Vec<Vec3>, Vec<Vec3>)> {
    let used: Vec<_> = part
        .targets
        .iter()
        .zip(weights)
        .filter(|(_, w)| **w != 0.0)
        .collect();
    if used.is_empty() {
        return None;
    }
    let mut positions = part.positions.clone();
    let mut normals = part.normals.clone();
    for (target, &w) in used {
        for (p, d) in positions.iter_mut().zip(&target.positions) {
            *p += *d * w;
        }
        for (n, d) in normals.iter_mut().zip(&target.normals) {
            *n += *d * w;
        }
    }
    if part.flat {
        // Blending the turns of the targets' faces doesn't turn a face as the blend moves it.
        normals = flat_normals(&positions, &part.indices);
    }
    for (n, &rest) in normals.iter_mut().zip(&part.normals) {
        *n = n.normalized().unwrap_or(rest);
    }
    Some((positions, normals))
}

/// The weights of `count` targets that a morph channel gives at `t`, as [`sample`] does.
pub(crate) fn sample_morph(morph: &Morph, count: usize, t: f32) -> Vec<f32> {
    let times = &morph.times;
    let cubic = morph.interpolation == Interpolation::CubicSpline;
    let set = |k: usize, which: usize| {
        let start = if cubic {
            (3 * k + which) * count
        } else {
            k * count
        };
        &morph.values[start..start + count]
    };
    let value = |k: usize| set(k, 1);
    let next = times.partition_point(|&time| time <= t);
    if next == 0 {
        return value(0).to_vec();
    }
    if next == times.len() {
        return value(times.len() - 1).to_vec();
    }
    let k = next - 1;
    let span = times[next] - times[k];
    let s = (t - times[k]) / span;
    let (a, b) = (value(k), value(next));
    match morph.interpolation {
        Interpolation::Step => a.to_vec(),
        Interpolation::Linear => (0..count).map(|i| a[i] + (b[i] - a[i]) * s).collect(),
        Interpolation::CubicSpline => {
            let (s2, s3) = (s * s, s * s * s);
            let (out_tangent, in_tangent) = (set(k, 2), set(next, 0));
            (0..count)
                .map(|i| {
                    (2.0 * s3 - 3.0 * s2 + 1.0) * a[i]
                        + span * (s3 - 2.0 * s2 + s) * out_tangent[i]
                        + (-2.0 * s3 + 3.0 * s2) * b[i]
                        + span * (s3 - s2) * in_tangent[i]
                })
                .collect()
        }
    }
}

/// The value of a channel at `t`.
pub(crate) fn sample(channel: &Channel, t: f32) -> [f32; 4] {
    let times = &channel.times;
    let cubic = channel.interpolation == Interpolation::CubicSpline;
    // With cubic splines the value is the middle one of three.
    let value = |k: usize| {
        if cubic {
            channel.values[3 * k + 1]
        } else {
            channel.values[k]
        }
    };
    let next = times.partition_point(|&time| time <= t);
    if next == 0 {
        return value(0);
    }
    if next == times.len() {
        return value(times.len() - 1);
    }
    let k = next - 1;
    let span = times[next] - times[k];
    let s = (t - times[k]) / span;
    let rotation = channel.path == Path::Rotation;
    match channel.interpolation {
        Interpolation::Step => value(k),
        Interpolation::Linear if rotation => slerp(value(k), value(next), s),
        Interpolation::Linear => lerp(value(k), value(next), s),
        Interpolation::CubicSpline => {
            let (s2, s3) = (s * s, s * s * s);
            let out_tangent = channel.values[3 * k + 2];
            let in_tangent = channel.values[3 * next];
            let (a, b) = (value(k), value(next));
            let mut v = [0.0; 4];
            for i in 0..4 {
                v[i] = (2.0 * s3 - 3.0 * s2 + 1.0) * a[i]
                    + span * (s3 - 2.0 * s2 + s) * out_tangent[i]
                    + (-2.0 * s3 + 3.0 * s2) * b[i]
                    + span * (s3 - s2) * in_tangent[i];
            }
            v
        }
    }
}

fn lerp(a: [f32; 4], b: [f32; 4], s: f32) -> [f32; 4] {
    [0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * s)
}

/// On the short way, at a constant speed.
fn slerp(a: [f32; 4], mut b: [f32; 4], s: f32) -> [f32; 4] {
    use kepler_math::f32::{acos, sin};
    let mut dot: f32 = (0..4).map(|i| a[i] * b[i]).sum();
    if dot < 0.0 {
        b = b.map(|x| -x);
        dot = -dot;
    }
    // Nearly the same rotation: a line is as good, and `sin` would be nearly zero.
    if dot > 0.9995 {
        return lerp(a, b, s);
    }
    let angle = acos(dot);
    let whole = sin(angle);
    let (wa, wb) = (sin((1.0 - s) * angle) / whole, sin(s * angle) / whole);
    [0, 1, 2, 3].map(|i| a[i] * wa + b[i] * wb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    fn channel(path: Path, interpolation: Interpolation, values: Vec<[f32; 4]>) -> Channel {
        Channel {
            node: 0,
            path,
            interpolation,
            times: vec![1.0, 2.0],
            values,
        }
    }

    #[test]
    fn a_channel_holds_its_ends_and_goes_between_them() {
        let c = channel(
            Path::Translation,
            Interpolation::Linear,
            vec![[0.0, 0.0, 0.0, 0.0], [4.0, 2.0, 0.0, 0.0]],
        );
        assert_eq!(sample(&c, 0.0), [0.0; 4]);
        assert_eq!(sample(&c, 1.25), [1.0, 0.5, 0.0, 0.0]);
        assert_eq!(sample(&c, 9.0), [4.0, 2.0, 0.0, 0.0]);
        let step = Channel {
            interpolation: Interpolation::Step,
            ..c
        };
        assert_eq!(sample(&step, 1.9), [0.0; 4]);
        assert_eq!(sample(&step, 2.0), [4.0, 2.0, 0.0, 0.0]);
    }

    #[test]
    fn a_rotation_turns_at_a_constant_speed_on_the_short_way() {
        let q = |angle: f32| {
            let q = Quat::from_axis_angle(Vec3::Z, angle);
            [q.x, q.y, q.z, q.w]
        };
        let c = channel(
            Path::Rotation,
            Interpolation::Linear,
            vec![q(0.0), q(FRAC_PI_2)],
        );
        let third = sample(&c, 1.0 + 1.0 / 3.0);
        for (got, want) in third.iter().zip(q(FRAC_PI_2 / 3.0)) {
            assert!((got - want).abs() < 1e-6, "{third:?}");
        }
        // The same end as a negative quaternion: still a sixth of a turn, not the long way.
        let negative = q(FRAC_PI_2).map(|x| -x);
        let c = channel(
            Path::Rotation,
            Interpolation::Linear,
            vec![q(0.0), negative],
        );
        let half = sample(&c, 1.5);
        for (got, want) in half.iter().zip(q(FRAC_PI_2 / 2.0)) {
            assert!((got - want).abs() < 1e-6, "{half:?}");
        }
    }

    #[test]
    fn a_cubic_spline_meets_its_values_and_follows_its_tangents() {
        let zero = [0.0; 4];
        // In-tangent, value, out-tangent, twice. Flat tangents ease in and out.
        let c = channel(
            Path::Translation,
            Interpolation::CubicSpline,
            vec![zero, zero, zero, zero, [2.0, 0.0, 0.0, 0.0], zero],
        );
        assert_eq!(sample(&c, 1.0), zero);
        assert_eq!(sample(&c, 2.0), [2.0, 0.0, 0.0, 0.0]);
        assert_eq!(sample(&c, 1.5), [1.0, 0.0, 0.0, 0.0]);
        assert!(sample(&c, 1.25)[0] < 0.5);
        // A steep out-tangent overshoots at first.
        let steep = channel(
            Path::Translation,
            Interpolation::CubicSpline,
            vec![zero, zero, [8.0, 0.0, 0.0, 0.0], zero, zero, zero],
        );
        assert!(sample(&steep, 1.25)[0] > 0.5);
    }
}
