//! Clips from other files: a tool that makes animations often writes each clip to a file of its
//! own, with only the skeleton.

use crate::{Channel, Clip, Error, Interpolation, Model, Path, pose::sample};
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
        if channels.is_empty() {
            return Err(Error(format!(
                "clip {}: none of its nodes is in the model",
                source.name
            )));
        }
        let seconds = channels
            .iter()
            .filter_map(|c| c.times.last())
            .fold(0.0, |a: f32, &b| a.max(b));
        self.clips.push(Clip {
            name: name.to_owned(),
            seconds,
            channels,
            markers: vec![],
        });
        Ok(self.clips.len() - 1)
    }

    /// Makes clip `clip` end where it starts, for a clip that loops. Over its last `seconds`, each
    /// channel blends towards its value at the start, a little more at each key, so the loop has no
    /// pop at its seam. A channel that already ends where it starts doesn't change.
    ///
    /// The blend adds the difference rather than mixing in the first pose, so the motion of those
    /// keys stays: a foot that goes back under the body still goes back.
    pub fn close_loop(&mut self, clip: usize, seconds: f32) {
        let Some(clip) = self.clips.get_mut(clip) else {
            return;
        };
        let length = clip.seconds;
        if !(seconds > 0.0 && length > 0.0) {
            return;
        }
        let from = kepler_math::f32::max(length - seconds, 0.0);
        for channel in &mut clip.channels {
            let (mut first, last) = (sample(channel, 0.0), sample(channel, length));
            // The same turn has two signs. Blend towards the near one.
            let dot: f32 = (0..4).map(|i| first[i] * last[i]).sum();
            if channel.path == Path::Rotation && dot < 0.0 {
                first = first.map(|x| -x);
            }
            let gap = [0, 1, 2, 3].map(|i| first[i] - last[i]);
            if gap == [0.0; 4] {
                continue;
            }
            let cubic = channel.interpolation == Interpolation::CubicSpline;
            if !cubic {
                // Keys where the blend starts and ends, so that it starts from nothing and ends
                // on the first value even if the channel's keys are few or end early.
                for t in [from, length] {
                    let at = channel.times.partition_point(|&k| k < t);
                    if channel.times.get(at) != Some(&t) {
                        let value = sample(channel, t);
                        channel.times.insert(at, t);
                        channel.values.insert(at, value);
                    }
                }
            }
            for (k, &t) in channel.times.iter().enumerate() {
                if t <= from {
                    continue;
                }
                let part = kepler_math::f32::min((t - from) / (length - from), 1.0);
                // With cubic splines the value is the middle one of three.
                let v = &mut channel.values[if cubic { 3 * k + 1 } else { k }];
                for i in 0..4 {
                    v[i] += gap[i] * part;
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
