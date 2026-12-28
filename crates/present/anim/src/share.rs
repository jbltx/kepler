//! Clips from other files: a tool that makes animations often writes each clip to a file of its
//! own, with only the skeleton.

use crate::{Channel, Clip, Error, Interpolation, Model, Path};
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
