//! Clips from other files: a tool that makes animations often writes each clip to a file of its
//! own, with only the skeleton.

use crate::{Channel, Clip, Error, Interpolation, Model, Morph, Path, pose::sample};
use std::collections::BTreeMap;

impl Model {
    /// Adds clip `clip` of `from`, a model with the same bones, as `name`. Each channel finds its
    /// node by name. Channels of a node that this model lacks are left out.
    ///
    /// # Errors
    /// If `from` has no such clip, or no channel of it finds its node here.
    pub fn add_clip(&mut self, from: &Model, clip: usize, name: &str) -> Result<usize, Error> {
        let source = from
            .clips
            .get(clip)
            .ok_or_else(|| Error(format!("no clip {clip}")))?;
        let mut by_name = BTreeMap::new();
        for (i, node) in self.nodes.iter().enumerate() {
            if let Some(name) = &node.name {
                // The first of two with the same name, as `Model::clip` finds the first.
                by_name.entry(name.as_str()).or_insert(i);
            }
        }
        let channels: Vec<Channel> = source
            .channels
            .iter()
            .filter_map(|channel| {
                let name = from.nodes[channel.node].name.as_deref()?;
                let node = *by_name.get(name)?;
                // A clip can't move a node that has a matrix.
                self.nodes[node].matrix.is_none().then(|| Channel {
                    node,
                    ..channel.clone()
                })
            })
            .collect();
        // Only onto a node with as many morph targets.
        let morphs: Vec<Morph> = source
            .morphs
            .iter()
            .filter_map(|morph| {
                let name = from.nodes[morph.node].name.as_deref()?;
                let node = *by_name.get(name)?;
                (self.nodes[node].weights.len() == from.nodes[morph.node].weights.len()).then(
                    || Morph {
                        node,
                        ..morph.clone()
                    },
                )
            })
            .collect();
        if channels.is_empty() && morphs.is_empty() {
            return Err(Error(format!(
                "clip {}: none of its nodes is in the model",
                source.name
            )));
        }
        let seconds = channels
            .iter()
            .map(|c| &c.times)
            .chain(morphs.iter().map(|m| &m.times))
            .filter_map(|times| times.last())
            .fold(0.0, |a: f32, &b| a.max(b));
        self.clips.push(Clip {
            name: name.to_owned(),
            seconds,
            channels,
            markers: vec![],
            morphs,
            loops: false,
        });
        Ok(self.clips.len() - 1)
    }

    /// Makes clip `clip` end where it starts, for a clip that loops. Over its last `seconds`, each
    /// channel blends towards its value at the start, a little more at each key, so the loop has no
    /// pop at its seam. A channel that already ends where it starts doesn't change.
    ///
    /// The blend adds the difference rather than mixing in the first pose, so the motion of those
    /// keys stays: a foot that goes back under the body still goes back. A channel with steps
    /// closes in steps, at its keys: the last one before the seam holds the first value.
    pub fn close_loop(&mut self, clip: usize, seconds: f32) {
        let Some(clip) = self.clips.get_mut(clip) else {
            return;
        };
        let length = clip.seconds;
        if !(seconds > 0.0 && length > 0.0) {
            return;
        }
        let from = kepler_math::f32::max(length - seconds, 0.0);
        // A blend too short to show in `f32` would divide by zero.
        if from >= length {
            return;
        }
        for channel in &mut clip.channels {
            let step = channel.interpolation == Interpolation::Step;
            // A step's key at the seam only shows at the seam: the pop is from the hold before it.
            let last = if step {
                held(channel, length)
            } else {
                sample(channel, length)
            };
            let mut first = sample(channel, 0.0);
            // The same turn has two signs. Blend towards the near one.
            let dot: f32 = (0..4).map(|i| first[i] * last[i]).sum();
            if channel.path == Path::Rotation && dot < 0.0 {
                first = first.map(|x| -x);
            }
            let gap = [0, 1, 2, 3].map(|i| first[i] - last[i]);
            if gap != [0.0; 4] {
                close(channel, gap, from, length);
            }
            if step {
                // A key at the seam starts the next loop, so it takes the first value.
                for k in channel.times.partition_point(|&t| t < length)..channel.times.len() {
                    channel.values[k] = first;
                }
            }
        }
    }

    /// Keeps the node `node` where clip `clip` starts it along X and Z, and lets it move only up
    /// and down. For a clip that steps away, where the game says where a character is.
    pub fn hold_in_place(&mut self, clip: usize, node: &str) {
        let Some(clip) = self.clips.get_mut(clip) else {
            return;
        };
        let nodes = &self.nodes;
        let moves = |c: &&mut Channel| {
            c.path == Path::Translation && nodes[c.node].name.as_deref() == Some(node)
        };
        for channel in clip.channels.iter_mut().filter(moves) {
            // With cubic splines each time has an in-tangent, a value and an out-tangent.
            let (width, value) = match channel.interpolation {
                Interpolation::CubicSpline => (3, 1),
                Interpolation::Step | Interpolation::Linear => (1, 0),
            };
            let first = channel.values[value];
            for key in channel.values.chunks_exact_mut(width) {
                for (i, v) in key.iter_mut().enumerate() {
                    let (x, z) = if i == value {
                        (first[0], first[2])
                    } else {
                        (0.0, 0.0)
                    };
                    v[0] = x;
                    v[2] = z;
                }
            }
        }
    }
}

/// Adds `gap` to `channel`, from none of it at `from` to all of it at `length`.
fn close(channel: &mut Channel, gap: [f32; 4], from: f32, length: f32) {
    let cubic = channel.interpolation == Interpolation::CubicSpline;
    let step = channel.interpolation == Interpolation::Step;
    // Keys where the blend starts and ends, so that it starts from nothing and ends on the first
    // value even if the channel's keys are few or end early.
    for t in [from, length] {
        let at = channel.times.partition_point(|&k| k < t);
        if channel.times.get(at) == Some(&t) {
            continue;
        }
        let value = sample(channel, t);
        if cubic {
            // The same curve with one more key: its tangent is the slope there. Before the first
            // key or after the last the channel holds still, so the key that now leads there
            // must hold still too.
            let slope = slope(channel, t);
            if at == 0 {
                channel.values[0] = [0.0; 4];
            } else if at == channel.times.len() {
                channel.values[3 * at - 1] = [0.0; 4];
            }
            channel.values.splice(3 * at..3 * at, [slope, value, slope]);
        } else {
            channel.values.insert(at, value);
        }
        channel.times.insert(at, t);
    }
    // The blend grows at this rate: a cubic channel's tangents take it too, so that its curve
    // between keys gets the same blend as its keys.
    let rate = gap.map(|g| g / (length - from));
    for k in 0..channel.times.len() {
        let t = channel.times[k];
        // A step holds its value until the next key, so it takes the blend of where it ends.
        let end = if step {
            channel.times.get(k + 1).copied().unwrap_or(t)
        } else {
            t
        };
        // The first key of a step also holds before it, back to the start.
        if end < from || (step && k == 0) {
            continue;
        }
        let part = kepler_math::f32::min((end - from) / (length - from), 1.0);
        if cubic {
            // An in-tangent, a value and an out-tangent.
            let key = &mut channel.values[3 * k..3 * k + 3];
            for i in 0..4 {
                key[1][i] += gap[i] * part;
                if t > from {
                    key[0][i] += rate[i];
                }
                if t < length {
                    key[2][i] += rate[i];
                }
            }
        } else {
            let v = &mut channel.values[k];
            for i in 0..4 {
                v[i] += gap[i] * part;
            }
        }
    }
}

/// The value a step `channel` holds just before `t`.
fn held(channel: &Channel, t: f32) -> [f32; 4] {
    let at = channel.times.partition_point(|&k| k < t);
    channel.values[at.saturating_sub(1)]
}

/// How fast a cubic `channel` changes at `t`, per second.
fn slope(channel: &Channel, t: f32) -> [f32; 4] {
    let times = &channel.times;
    let next = times.partition_point(|&time| time <= t);
    if next == 0 || next == times.len() {
        return [0.0; 4];
    }
    let k = next - 1;
    let span = times[next] - times[k];
    let s = (t - times[k]) / span;
    let s2 = s * s;
    let (a, out_tangent) = (channel.values[3 * k + 1], channel.values[3 * k + 2]);
    let (in_tangent, b) = (channel.values[3 * next], channel.values[3 * next + 1]);
    [0, 1, 2, 3].map(|i| {
        (6.0 * s2 - 6.0 * s) * (a[i] - b[i]) / span
            + (3.0 * s2 - 4.0 * s + 1.0) * out_tangent[i]
            + (3.0 * s2 - 2.0 * s) * in_tangent[i]
    })
}

#[cfg(test)]
mod tests {
    use crate::{Model, Path, TEST_FIGURE};
    use kepler_math::Vec3;

    fn model() -> Model {
        Model::from_glb(TEST_FIGURE).unwrap()
    }

    #[test]
    fn a_clip_of_another_file_moves_the_nodes_of_the_same_name() {
        let from = model();
        let mut to = model();
        // In another order, so that indices differ and only names match.
        to.nodes.swap(1, 2);
        let walk = from.clip("walk").unwrap();
        let added = to.add_clip(&from, walk, "stroll").unwrap();
        assert_eq!(to.clip("stroll"), Some(added));
        let clip = &to.clips[added];
        assert_eq!(clip.seconds, 1.0);
        let names: Vec<_> = clip
            .channels
            .iter()
            .map(|c| to.nodes[c.node].name.as_deref().unwrap())
            .collect();
        let before: Vec<_> = from.clips[walk]
            .channels
            .iter()
            .map(|c| from.nodes[c.node].name.as_deref().unwrap())
            .collect();
        assert_eq!(names, before);
    }

    #[test]
    fn a_clip_without_a_known_node_is_refused() {
        let from = model();
        let mut to = model();
        for node in &mut to.nodes {
            node.name = Some("other".into());
        }
        assert!(to.add_clip(&from, 0, "idle").is_err());
        assert!(to.add_clip(&from, 99, "idle").is_err());
    }

    #[test]
    fn a_closed_loop_ends_where_it_starts_without_a_pop() {
        use crate::{Channel, Interpolation};
        use kepler_math::Quat;
        let mut model = model();
        let walk = model.clip("walk").unwrap();
        let quarter = Quat::from_axis_angle(Vec3::Y, 0.4);
        let [x, y, z, w] = [quarter.x, quarter.y, quarter.z, quarter.w];
        let clip = &mut model.clips[walk];
        assert_eq!(clip.seconds, 1.0);
        clip.channels = vec![
            // Forward a metre, and it doesn't come back.
            Channel {
                node: 1,
                path: Path::Translation,
                interpolation: Interpolation::Linear,
                times: vec![0.0, 0.5, 1.0],
                values: vec![[0.0; 4], [0.0, 0.0, 0.5, 0.0], [0.0, 0.0, 1.0, 0.0]],
            },
            // Turns, and ends on the same turn with the other sign: no gap.
            Channel {
                node: 2,
                path: Path::Rotation,
                interpolation: Interpolation::Linear,
                times: vec![0.0, 0.5, 1.0],
                values: vec![[x, y, z, w], [0.0, 0.0, 0.0, 1.0], [-x, -y, -z, -w]],
            },
        ];
        let before = model.clone();
        model.close_loop(walk, 0.25);
        let at = |m: &Model, s: f32| m.pose(Some(walk), s).locals[1].translation;
        assert_eq!(at(&model, 1.0), at(&model, 0.0));
        // Before the blend nothing changes, and in it the gap closes a little at a time.
        for s in [0.0, 0.3, 0.75] {
            assert_eq!(at(&model, s), at(&before, s));
        }
        let half = at(&model, 0.875).z;
        assert!((half - (0.875 - 0.5)).abs() < 1e-6, "{half}");
        // The turn already met itself.
        assert_eq!(
            model.clips[walk].channels[1],
            before.clips[walk].channels[1]
        );
    }

    #[test]
    fn a_closed_loop_blends_a_channel_that_ends_early() {
        use crate::{Channel, Interpolation};
        let mut model = model();
        let walk = model.clip("walk").unwrap();
        model.clips[walk].channels = vec![Channel {
            node: 1,
            path: Path::Translation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 0.25],
            values: vec![[0.0; 4], [2.0, 0.0, 0.0, 0.0]],
        }];
        model.close_loop(walk, 0.5);
        let at = |s: f32| model.pose(Some(walk), s).locals[1].translation.x;
        assert_eq!((at(0.25), at(0.5), at(1.0)), (2.0, 2.0, 0.0));
        assert!((at(0.75) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_closed_loop_with_steps_holds_the_first_value_before_the_seam() {
        use crate::{Channel, Interpolation};
        let mut model = model();
        let walk = model.clip("walk").unwrap();
        model.clips[walk].channels = vec![Channel {
            node: 1,
            path: Path::Translation,
            interpolation: Interpolation::Step,
            times: vec![0.0, 0.5, 0.75],
            values: vec![[0.0; 4], [2.0, 0.0, 0.0, 0.0], [2.0, 0.0, 0.0, 0.0]],
        }];
        model.close_loop(walk, 0.5);
        let at = |s: f32| model.pose(Some(walk), s).locals[1].translation.x;
        // Each hold takes the blend of where it ends: half of it at 0.75, all of it at the seam.
        assert_eq!((at(0.25), at(0.6), at(0.9), at(0.99)), (0.0, 1.0, 0.0, 0.0));
    }

    #[test]
    fn a_closed_loop_with_a_step_at_the_seam_closes_from_the_hold_before_it() {
        use crate::{Channel, Interpolation};
        let x = |x: f32| [x, 0.0, 0.0, 0.0];
        // Ends on another value, and ends on the first value but holds another before it.
        for end in [3.0, 0.0] {
            let mut model = model();
            let walk = model.clip("walk").unwrap();
            model.clips[walk].channels = vec![Channel {
                node: 1,
                path: Path::Translation,
                interpolation: Interpolation::Step,
                times: vec![0.0, 0.5, 1.0],
                values: vec![x(0.0), x(2.0), x(end)],
            }];
            model.close_loop(walk, 0.5);
            let at = |s: f32| model.pose(Some(walk), s).locals[1].translation.x;
            assert_eq!((at(0.25), at(0.99), at(1.0)), (0.0, 0.0, 0.0), "end {end}");
        }
    }

    #[test]
    fn a_blend_too_short_to_show_changes_nothing() {
        use crate::{Channel, Interpolation};
        let mut model = model();
        let walk = model.clip("walk").unwrap();
        let x = |x: f32| [x, 0.0, 0.0, 0.0];
        model.clips[walk].channels = vec![Channel {
            node: 1,
            path: Path::Translation,
            interpolation: Interpolation::CubicSpline,
            times: vec![0.0, 1.0],
            values: vec![x(0.0), x(0.0), x(1.0), x(1.0), x(1.0), x(0.0)],
        }];
        let before = model.clone();
        model.close_loop(walk, 1e-9);
        assert_eq!(model.clips[walk], before.clips[walk]);
    }

    #[test]
    fn a_closed_loop_blends_a_cubic_channel_between_its_keys() {
        use crate::{Channel, Interpolation};
        let mut model = model();
        let walk = model.clip("walk").unwrap();
        let x = |x: f32| [x, 0.0, 0.0, 0.0];
        model.clips[walk].channels = vec![
            // Over the whole clip, with tangents: the blend starts inside its one span.
            Channel {
                node: 1,
                path: Path::Translation,
                interpolation: Interpolation::CubicSpline,
                times: vec![0.0, 1.0],
                values: vec![x(5.0), x(0.0), x(3.0), x(-1.0), x(1.0), x(7.0)],
            },
            // Starts after the blend does, and ends before the clip.
            Channel {
                node: 2,
                path: Path::Translation,
                interpolation: Interpolation::CubicSpline,
                times: vec![0.6, 0.8],
                values: vec![x(4.0), x(0.0), x(2.0), x(-2.0), x(1.0), x(6.0)],
            },
        ];
        let before = model.clone();
        model.close_loop(walk, 0.5);
        for node in [1, 2] {
            let at = |m: &Model, s: f32| m.pose(Some(walk), s).locals[node].translation.x;
            let gap = at(&before, 0.0) - at(&before, 1.0);
            for k in 0..=20 {
                let s = k as f32 / 20.0;
                let part = ((s - 0.5) / 0.5).max(0.0);
                let want = at(&before, s) + gap * part;
                let got = at(&model, s);
                assert!(
                    (got - want).abs() < 1e-5,
                    "node {node} at {s}: {got} != {want}"
                );
            }
        }
    }

    #[test]
    fn a_node_held_in_place_only_moves_up_and_down() {
        let mut model = model();
        let walk = model.clip("walk").unwrap();
        let lower = model
            .nodes
            .iter()
            .position(|n| n.name.as_deref() == Some("lower"));
        let lower = lower.unwrap();
        // A step of a metre along X and Z, and a bob of 10 cm.
        let mut step = model.clips[walk].channels[0].clone();
        step.node = lower;
        step.path = Path::Translation;
        step.values = vec![
            [0.0, 0.0, 0.0, 0.0],
            [0.5, 0.1, 0.5, 0.0],
            [1.0, 0.0, 1.0, 0.0],
        ];
        model.clips[walk].channels.push(step);
        model.hold_in_place(walk, "lower");
        let at = |seconds| model.pose(Some(walk), seconds).locals[lower].translation;
        assert_eq!(at(1.0), Vec3::ZERO);
        assert_eq!(at(0.5), Vec3::new(0.0, 0.1, 0.0));
    }
}
