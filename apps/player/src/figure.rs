//! Characters as skinned models: the clip follows what each does in the game. Only the picture
//! knows a pose, so no model can change a state hash.

use kepler_anim::{
    Animator, Clips, Doing, Ik, Image, Map, Matrix, Mode, Model, Pose, Skinned, States, TEST_FIGURE,
};
use kepler_math::{Quat, Transform, Vec3};
use kepler_render::{
    Figure, Filter, MorphTarget, Morphs, Sampling, Samplings, Skin, Texture, Topology, Wrap,
};
use std::sync::Arc;

/// The states that the player plays in its own way: those with the `role` `walk`, `run` and
/// `on-origin` in the project's `states.toml`. A project without one of them plays its clips as
/// they are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Roles {
    /// Plays as fast as the character goes, so that its planted feet stay put.
    pub walk: Option<Doing>,
    /// The same, from the speed at which it runs instead of walking. See [`Character::gait`].
    pub run: Option<Doing>,
    /// Its clip keeps the hips on the standing origin, as a fall onto a ragdoll needs.
    pub on_origin: Option<Doing>,
}

impl Roles {
    /// The states of `states` with the roles the player knows.
    #[must_use]
    pub fn of(states: &States) -> Self {
        Self {
            walk: states.role("walk"),
            run: states.role("run"),
            on_origin: states.role("on-origin"),
        }
    }
}

/// A model and the clip of each state, loaded once.
#[derive(Debug, PartialEq)]
pub struct Character {
    pub model: Model,
    pub clips: Clips,
    pub roles: Roles,
    /// The lowest and the highest point of the model at rest, on Y.
    pub feet: f32,
    pub height: f32,
    /// How fast the floor goes under the planted feet of its walk, in units of the model for each
    /// second of the clip. See [`Model::stride_speed`].
    pub walk_stride: Option<f32>,
    /// The same for its run, if it has a run clip of its own.
    pub run_stride: Option<f32>,
    /// The mesh of each part of the model, made once so that the renderer finds it again in each
    /// frame: only the joints move.
    pub meshes: Vec<Mesh>,
}

/// The vertices of a part before its joints move them, and its joints and their weights.
#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    pub positions: Arc<[Vec3]>,
    pub normals: Arc<[Vec3]>,
    pub joints: Arc<[[u16; 4]]>,
    pub weights: Arc<[[f32; 4]]>,
    /// Its morph targets, empty without.
    pub targets: Arc<[MorphTarget]>,
}

impl Mesh {
    /// A part without a skin moves with its node: [`Model::rig`] gives it the one matrix of its
    /// node, so each vertex goes with joint 0 alone.
    fn of(part: &kepler_anim::Part) -> Self {
        let (joints, weights) = if part.joints.is_empty() {
            let count = part.positions.len();
            (vec![[0; 4]; count], vec![[1.0, 0.0, 0.0, 0.0]; count])
        } else {
            (part.joints.clone(), part.weights.clone())
        };
        Self {
            positions: part.positions.as_slice().into(),
            normals: part.normals.as_slice().into(),
            joints: joints.into(),
            weights: weights.into(),
            targets: (part.targets.iter())
                .map(|t| MorphTarget {
                    positions: t.positions.clone(),
                    normals: t.normals.clone(),
                })
                .collect(),
        }
    }
}

impl Character {
    /// `markers` is the text of the marker file beside `glb`, which changes the markers of its
    /// first clip. See [`Model::mark`]. `states` names the clip of each state, and its roles the
    /// states the player plays in its own way. See [`Roles`].
    ///
    /// # Errors
    /// If the engine can't read `glb` or `markers`, or `glb` has no triangles.
    pub fn new(glb: &[u8], markers: Option<&str>, states: &States) -> Result<Self, String> {
        let model = Model::from_glb(glb).map_err(|e| e.to_string())?;
        let character = Self::of_model(model, markers, states)?;
        // `scale` fits it to a body by its height. A project gives the scale of its models itself,
        // so those can be flat.
        if character.height <= 0.0 {
            return Err("the model has no height".into());
        }
        Ok(character)
    }

    /// As [`Character::new`], for a model that is read already, such as from a `.gltf` file.
    ///
    /// # Errors
    /// If the engine can't read `markers`, or `model` has no triangles.
    pub fn of_model(
        mut model: Model,
        markers: Option<&str>,
        states: &States,
    ) -> Result<Self, String> {
        let clips = Clips::fit(&mut model, states);
        for clip in 0..model.clips.len() {
            if model.loops(clip) {
                model.close_loop(clip, SEAM);
            }
            let markers = if clip == 0 { markers } else { None };
            model.mark(clip, markers).map_err(|e| e.to_string())?;
        }
        let (low, high) = model.bounds().ok_or("the model has no triangles")?;
        let height = high.y - low.y;
        if !height.is_finite() {
            return Err("the model has no finite height".into());
        }
        let mut character = Self {
            clips,
            roles: Roles::of(states),
            meshes: model.parts.iter().map(Mesh::of).collect(),
            model,
            feet: low.y,
            height,
            walk_stride: None,
            run_stride: None,
        };
        character.measure_strides();
        Ok(character)
    }

    fn measure_strides(&mut self) {
        let stride = |doing: Option<Doing>| self.model.stride_speed(self.clips.get(doing?)?);
        self.walk_stride = stride(self.roles.walk);
        self.run_stride = match self.roles.run {
            Some(run) if self.clips.has(run) => stride(Some(run)),
            _ => None,
        };
    }

    /// The speed in metres in a second from which it runs instead of walking, at `scale` metres
    /// for each unit of the model. There both clips play as far from rate 1, the walk faster and
    /// the run slower. `None` without both strides: then [`Character::gait`] never changes.
    pub fn run_from(&self, scale: f32) -> Option<f32> {
        let (walk, run) = (self.walk_stride?, self.run_stride?);
        Some(scale * (walk * run).sqrt())
    }

    /// What it plays while it goes `speed` metres in a second at `scale` metres for each unit of
    /// the model: its run from [`Character::run_from`] on, and with a run but no walk
    /// stride, else its walk. `None` if the project names neither.
    pub fn gait(&self, speed: f32, scale: f32) -> Option<Doing> {
        match (self.run_from(scale), self.run_stride) {
            (Some(from), _) if speed >= from => self.roles.run,
            (None, Some(_)) => self.roles.run,
            _ => self.roles.walk,
        }
    }

    /// The rate at which the clip of `doing` plays while it goes `speed` metres in a second at
    /// `scale` metres for each unit of the model, so that its planted feet stay put. 1 for a clip
    /// that doesn't go, or without planted feet.
    pub fn rate(&self, doing: Doing, speed: f32, scale: f32) -> f32 {
        let stride = if Some(doing) == self.roles.walk {
            self.walk_stride
        } else if Some(doing) == self.roles.run {
            self.run_stride.or(self.walk_stride)
        } else {
            None
        };
        match stride {
            Some(stride) if speed > 0.0 && scale > 0.0 => speed / (scale * stride),
            _ => 1.0,
        }
    }

    /// Adds the first clip of `from`, a model with the same bones, as `name`. See the project's
    /// `states.toml` for the names that each state plays. `markers` is the text of the marker file
    /// beside it, as in [`Character::new`]. With `in_place`, the hips stay where the clip starts
    /// them across the floor, because the game says where a character is. The clip of
    /// [`Roles::on_origin`] always keeps them on the standing origin, where the ragdoll's pelvis is.
    ///
    /// # Errors
    /// If the engine can't read `markers`, or `from` has no clip for these bones.
    pub fn with_clip_of(
        mut self,
        name: &str,
        from: &Model,
        markers: Option<&str>,
        in_place: bool,
    ) -> Result<Self, String> {
        let clip = self
            .model
            .add_clip(from, 0, name)
            .map_err(|e| e.to_string())?;
        if in_place {
            self.model.hold_in_place(clip, HIPS);
        }
        self.clips = Clips::fit(&mut self.model, &self.clips.states().clone());
        let gaits = [self.roles.walk, self.roles.run];
        if (gaits.iter().flatten()).any(|&d| self.clips.has(d) && self.clips.get(d) == Some(clip)) {
            start_at_first_key(&mut self.model, clip);
        }
        if self.roles.on_origin.and_then(|d| self.clips.get(d)) == Some(clip) {
            self.hold_on_origin(clip);
        }
        if self.model.loops(clip) {
            self.model.close_loop(clip, SEAM);
        }
        // After the fixes above, which move the feet.
        self.model.mark(clip, markers).map_err(|e| e.to_string())?;
        self.measure_strides();
        Ok(self)
    }

    /// Keeps the hips of clip `clip` on the standing origin along X and Z. A clip that ends down
    /// may fall a metre or two away, but down the game puts the model on the ragdoll's pelvis.
    fn hold_on_origin(&mut self, clip: usize) {
        self.model.hold_in_place(clip, HIPS);
        let nodes = &self.model.nodes;
        let channels = self.model.clips[clip].channels.iter_mut();
        let hips = channels.filter(|c| {
            c.path == kepler_anim::Path::Translation && nodes[c.node].name.as_deref() == Some(HIPS)
        });
        for channel in hips {
            // Each key now holds the first one's X and Z, and tangents hold zero.
            for v in &mut channel.values {
                v[0] = 0.0;
                v[2] = 0.0;
            }
        }
    }
}

/// Moves the keys of clip `clip` of `model` so that it starts at its first one. Unity AI's clips
/// start at 1/15 s, so a walk or a run held its first pose that long each time round: a tenth of a
/// run.
fn start_at_first_key(model: &mut Model, clip: usize) {
    let Some(c) = model.clips.get_mut(clip) else {
        return;
    };
    let firsts = c.channels.iter().filter_map(|ch| ch.times.first().copied());
    let first = firsts.fold(f32::INFINITY, f32::min);
    if first > 0.0 && first.is_finite() {
        for channel in &mut c.channels {
            for t in &mut channel.times {
                *t -= first;
            }
        }
        c.seconds -= first;
    }
}

/// Seconds at the end of a clip that loops in which it blends towards its first pose. The run of
/// the sample's player model ends about 1/60 s short of where it starts, so its right foot jumped
/// 6 to 7 cm at the seam, in the middle of a step. Over 0.1 s it still slid 4.7 cm of the 5 that a planted
/// foot may. See [`Model::close_loop`].
const SEAM: f32 = 0.15;

/// The root bone of a humanoid skeleton, as Unity names it.
pub const HIPS: &str = "Hips";

/// A character in the clip of a tick. It takes the place of the shape of its [`Seen`], at the place
/// of that.
///
/// [`Seen`]: crate::show::Seen
#[derive(Clone, Debug, PartialEq)]
pub struct Posed {
    pub character: Arc<Character>,
    pub animator: Animator,
    pub tick: u64,
    /// Metres for each unit of the model.
    pub scale: f32,
    /// How much longer it is along each axis of the model, besides `scale`. 1 as it is written.
    pub stretch: Vec3,
    /// From the place of the [`Seen`] to that of the model, in metres, turned as the [`Seen`] is.
    ///
    /// [`Seen`]: crate::show::Seen
    pub offset: Vec3,
    /// What holds its planted feet, as of this tick.
    pub ik: Ik,
}

/// The [`Posed::stretch`] of a model as it is written.
pub const PLAIN: Vec3 = Vec3::new(1.0, 1.0, 1.0);

impl Posed {
    /// A model of no character, in the clip of the rest state.
    pub fn resting(character: Arc<Character>, scale: f32, offset: Vec3, tick: u64) -> Self {
        let rest = character.clips.states().rest();
        let mut animator = Animator::new(rest, 0);
        animator.update(rest, tick);
        Self {
            character,
            animator,
            tick,
            scale,
            stretch: PLAIN,
            offset,
            ik: Ik::default(),
        }
    }

    /// Its parts, `part` of the way from the tick before to this one, as the rest of the picture.
    pub fn figures(&self, at: Transform, part: f32) -> Vec<Figure> {
        let at = Transform {
            position: at.position + at.rotation.rotate(self.offset),
            ..at
        };
        let c = &self.character;
        let mut pose = self.pose(at, part);
        // The card adds the morph targets, so the rig of a pose without their weights does.
        let shown = std::mem::take(&mut pose.weights);
        let rigs = c.model.rig(&pose);
        let stretch = Matrix::from_trs(Vec3::ZERO, Quat::IDENTITY, self.stretch);
        (c.model.parts.iter().zip(&c.meshes).zip(rigs))
            .map(|((part, mesh), rig)| {
                let morphs = (!mesh.targets.is_empty()).then(|| Morphs {
                    targets: mesh.targets.clone(),
                    weights: shown.get(part.node).map_or(&[][..], Vec::as_slice).into(),
                    flat: part.flat,
                });
                let skin = Skin {
                    joints: mesh.joints.clone(),
                    weights: mesh.weights.clone(),
                    matrices: (rig.matrices.iter()).map(|m| (stretch * *m).0).collect(),
                    morphs,
                };
                Figure {
                    positions: mesh.positions.clone(),
                    normals: mesh.normals.clone(),
                    skin: Some(skin),
                    ..figure(at, self.scale, part.unmoved())
                }
            })
            .collect()
    }
}

/// A part of a model, posed, as the renderer draws it.
fn figure(at: Transform, scale: f32, s: Skinned) -> Figure {
    let t = s.textures;
    let sampling = |map: &Option<Map>| map.as_ref().map_or_else(Sampling::default, sampling);
    let sampling = Samplings {
        base_color: sampling(&t.base_color),
        normal: sampling(&t.normal),
        surface: sampling(&t.metallic_roughness),
        occlusion: sampling(&t.occlusion),
        emissive: sampling(&t.emissive),
    };
    let picture = |map: Option<Map>| map.map(|m| texture(m.image));
    Figure {
        at,
        scale,
        positions: s.positions.into(),
        normals: s.normals.into(),
        indices: s.indices,
        topology: match s.mode {
            Mode::Triangles => Topology::Triangles,
            Mode::Lines => Topology::Lines,
            Mode::Points => Topology::Points,
        },
        color: s.color,
        uvs: s.uvs,
        base_color: picture(t.base_color),
        normal: picture(t.normal),
        material: kepler_render::Material {
            roughness: s.roughness,
            metalness: s.metalness,
        },
        surface: picture(t.metallic_roughness),
        occlusion: picture(t.occlusion),
        emissive: s.emissive,
        emissive_map: picture(t.emissive),
        uvs1: s.uvs1,
        colors: s.colors,
        opacity: s.opacity,
        alpha: match s.alpha {
            kepler_anim::Alpha::Opaque => kepler_render::Alpha::Opaque,
            kepler_anim::Alpha::Mask { cutoff } => kepler_render::Alpha::Mask { cutoff },
            kepler_anim::Alpha::Blend => kepler_render::Alpha::Blend,
        },
        double_sided: s.double_sided,
        sampling,
        skin: None,
    }
}

/// How the renderer reads a picture of a model.
fn sampling(map: &Map) -> Sampling {
    let wrap = |w: kepler_anim::Wrap| match w {
        kepler_anim::Wrap::Repeat => Wrap::Repeat,
        kepler_anim::Wrap::Mirror => Wrap::Mirror,
        kepler_anim::Wrap::Clamp => Wrap::Clamp,
    };
    let filter = |f: kepler_anim::Filter| match f {
        kepler_anim::Filter::Nearest => Filter::Nearest,
        kepler_anim::Filter::Linear => Filter::Linear,
    };
    let s = map.sampler;
    Sampling {
        set: map.set,
        transform: map.transform,
        wrap: s.wrap.map(wrap),
        magnify: filter(s.magnify),
        minify: filter(s.minify),
        mipmaps: s.mipmaps.map(filter),
        strength: map.strength,
    }
}

impl Posed {
    /// The pose of its model at `at`, the place of the model, `part` of the way from the tick
    /// before to this one, with its feet where its [`Ik`] holds them.
    pub fn pose(&self, at: Transform, part: f32) -> Pose {
        let c = &self.character;
        let before = self.tick.saturating_sub(1);
        let (clip, seconds) = self.animator.time(&c.model, &c.clips, before, part);
        self.ik
            .pose(&c.model, clip, seconds, &place(at, self.scale), &[])
    }
}

/// From the space of a model to the world, for a model at `at` with `scale` metres for each of its
/// units, as the renderer draws a [`Figure`].
pub fn place(at: Transform, scale: f32) -> Matrix {
    Matrix::from_trs(at.position, at.rotation, Vec3::new(scale, scale, scale))
}

/// The same bytes, so that the renderer sends them once.
fn texture(image: Image) -> Texture {
    Texture {
        size: [image.width, image.height],
        rgba: image.rgba,
    }
}

/// What the test model does in turn, a second each, until it is down.
const TURNS: [&str; 5] = ["idle", "walk", "cast", "hit", "down"];

/// A hash of the skinned test model at each of these ticks, while it does each of [`TURNS`] in turn.
/// Native and wasm builds must give the same.
pub fn digests(ticks: u64) -> Vec<u64> {
    let mut states = "rest = \"idle\"\n".to_owned();
    for name in TURNS {
        let loops = name == "idle" || name == "walk";
        states += &format!("[[state]]\nname = {name:?}\nclips = [{name:?}]\nloops = {loops}\n");
    }
    let states = States::new(&states).expect("the states read");
    let character = Character::new(TEST_FIGURE, None, &states).expect("the test model loads");
    let character = Arc::new(character);
    let states = character.clips.states();
    let turns = TURNS.map(|name| states.get(name).expect("each has a state"));
    let mut animator = Animator::new(states.rest(), 0);
    (1..=ticks)
        .map(|tick| {
            let turn =
                usize::try_from(tick / 60).map_or(TURNS.len() - 1, |t| t.min(TURNS.len() - 1));
            animator.update(turns[turn], tick);
            let posed = Posed {
                character: character.clone(),
                animator,
                tick,
                stretch: PLAIN,
                scale: 1.0,
                offset: Vec3::ZERO,
                ik: Ik::default(),
            };
            // FNV-1a over the bits of each position and normal.
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            // Skinned on the processor, with the same arithmetic as before the card did it.
            for figure in posed.figures(Transform::default(), 1.0) {
                let figure = figure.skinned();
                let numbers = figure.positions.iter().chain(figure.normals.iter());
                for bits in numbers.flat_map(|v| [v.x, v.y, v.z]).map(f32::to_bits) {
                    for byte in bits.to_le_bytes() {
                        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
                    }
                }
            }
            hash
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The states of the tests, with a clip of the test model for each of the usual roles.
    const STATES: &str = "rest = \"idle\"
[[state]]
name = \"down\"
clips = [\"down\"]
role = \"on-origin\"
[[state]]
name = \"walk\"
clips = [\"walk\"]
role = \"walk\"
loops = true
[[state]]
name = \"idle\"
clips = [\"idle\"]
loops = true
";

    /// The test model, a box of two bones.
    fn test_character() -> Arc<Character> {
        let states = States::new(STATES).unwrap();
        Arc::new(Character::new(TEST_FIGURE, None, &states).expect("the test model loads"))
    }

    fn walk(character: &Character) -> Doing {
        character.clips.states().get("walk").unwrap()
    }

    /// Each frame sends the joints alone: the mesh is the same `Arc` as before, and the card
    /// moves it where the processor would.
    #[test]
    fn a_figure_keeps_its_mesh_and_sends_only_its_joints() {
        let character = test_character();
        let posed = |tick| Posed {
            character: character.clone(),
            animator: Animator::new(walk(&character), 0),
            tick,
            stretch: PLAIN,
            scale: 1.0,
            offset: Vec3::ZERO,
            ik: Ik::default(),
        };
        let (a, b) = (posed(10), posed(20));
        let at = Transform::default();
        let (first, second) = (a.figures(at, 1.0), b.figures(at, 1.0));
        let skinned = character.model.skin(&a.pose(at, 1.0));
        assert_eq!(first.len(), skinned.len());
        for ((f, g), s) in first.iter().zip(&second).zip(&skinned) {
            assert!(Arc::ptr_eq(&f.positions, &g.positions));
            assert!(Arc::ptr_eq(&f.normals, &g.normals));
            assert_ne!(f.skin, g.skin, "the joints move");
            let moved = f.skinned();
            assert_eq!(
                (&*moved.positions, &*moved.normals),
                (&s.positions[..], &s.normals[..])
            );
        }
    }

    #[test]
    fn the_test_model_moves_in_each_clip_and_holds_still_when_down() {
        let digests = digests(5 * 60 + 30);
        for turn in 0..4 {
            let some = &digests[turn * 60 + 5..turn * 60 + 15];
            assert!(some.windows(2).all(|w| w[0] != w[1]), "turn {turn}");
        }
        // Down for more than a second: the clip holds its end.
        let down = &digests[5 * 60 + 10..];
        assert!(down.windows(2).all(|w| w[0] == w[1]));
    }

    /// Every material input of glTF that the model reads reaches the renderer.
    #[test]
    fn a_figure_carries_each_input_of_its_part() {
        use kepler_anim::{Alpha, Sampler, Textures};
        let image = Image {
            width: 1,
            height: 1,
            rgba: vec![1, 2, 3, 4].into(),
        };
        let map = |set| Map {
            image: image.clone(),
            set,
            sampler: Sampler {
                wrap: [kepler_anim::Wrap::Clamp, kepler_anim::Wrap::Mirror],
                magnify: kepler_anim::Filter::Nearest,
                minify: kepler_anim::Filter::Linear,
                mipmaps: None,
            },
            transform: [1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            strength: 0.5,
        };
        let skinned = |mode, alpha| Skinned {
            positions: vec![Vec3::X],
            normals: vec![Vec3::Y],
            indices: vec![0].into(),
            mode,
            color: [1, 2, 3],
            opacity: 0.25,
            alpha,
            double_sided: true,
            emissive: [0.5, 0.25, 0.0],
            roughness: 0.3,
            metalness: 0.7,
            uvs: vec![[0.1, 0.2]].into(),
            uvs1: vec![[0.3, 0.4]].into(),
            colors: vec![[0.5; 4]].into(),
            textures: Textures {
                base_color: Some(map(0)),
                normal: None,
                metallic_roughness: None,
                occlusion: Some(map(1)),
                emissive: Some(map(0)),
            },
        };
        let f = figure(
            Transform::default(),
            2.0,
            skinned(Mode::Lines, Alpha::Mask { cutoff: 0.4 }),
        );
        assert_eq!(f.topology, Topology::Lines);
        assert_eq!(f.alpha, kepler_render::Alpha::Mask { cutoff: 0.4 });
        assert_eq!(
            (f.opacity, f.double_sided, f.emissive),
            (0.25, true, [0.5, 0.25, 0.0])
        );
        assert_eq!((&*f.uvs1, &*f.colors), (&[[0.3, 0.4]][..], &[[0.5; 4]][..]));
        assert_eq!(f.occlusion, Some(texture(image.clone())));
        assert_eq!(f.emissive_map, Some(texture(image.clone())));
        assert_eq!(f.normal, None);
        let read = Sampling {
            set: 1,
            transform: [1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            wrap: [Wrap::Clamp, Wrap::Mirror],
            magnify: Filter::Nearest,
            minify: Filter::Linear,
            mipmaps: None,
            strength: 0.5,
        };
        assert_eq!(f.sampling.occlusion, read);
        assert_eq!(f.sampling.base_color, Sampling { set: 0, ..read });
        assert_eq!(f.sampling.normal, Sampling::default());
        for (mode, topology) in [
            (Mode::Triangles, Topology::Triangles),
            (Mode::Points, Topology::Points),
        ] {
            let f = figure(Transform::default(), 1.0, skinned(mode, Alpha::Blend));
            assert_eq!(
                (f.topology, f.alpha),
                (topology, kepler_render::Alpha::Blend)
            );
        }
        let f = figure(
            Transform::default(),
            1.0,
            skinned(Mode::Points, Alpha::Opaque),
        );
        assert_eq!(f.alpha, kepler_render::Alpha::Opaque);
        // Linear, and smaller copies read the nearest.
        let mut smooth = map(0);
        smooth.sampler = Sampler::default();
        smooth.sampler.wrap = [kepler_anim::Wrap::Repeat; 2];
        smooth.sampler.mipmaps = Some(kepler_anim::Filter::Nearest);
        assert_eq!(sampling(&smooth).mipmaps, Some(Filter::Nearest));
        assert_eq!(sampling(&smooth).wrap, [Wrap::Repeat; 2]);
    }
    /// Without a run clip it walks at any speed.
    #[test]
    fn without_a_run_it_walks_at_any_speed() {
        let test = test_character();
        assert_eq!(test.run_from(1.0), None);
        assert_eq!(test.gait(100.0, 1.0), Some(walk(&test)));
    }

    #[test]
    fn a_model_without_triangles_is_refused() {
        let states = States::new(ONE_STATE).unwrap();
        assert!(Character::new(b"glTF", None, &states).is_err());
        let character = Character::new(TEST_FIGURE, None, &states).unwrap();
        assert_eq!((character.feet, character.height), (0.0, 2.0));
    }

    /// A table of one state, which plays the walk clip of the test model.
    const ONE_STATE: &str =
        "rest = \"stand\"\n[[state]]\nname = \"stand\"\nclips = [\"walk\"]\nloops = true\n";

    /// The player knows no state by its name: a project's own table, with none of the states of
    /// the sample, loads a model and plays it.
    #[test]
    fn a_table_of_other_states_loads_a_model() {
        let states = States::new(ONE_STATE).unwrap();
        let character = Character::new(TEST_FIGURE, None, &states).unwrap();
        let stand = states.get("stand").unwrap();
        assert!(character.clips.has(stand));
        assert_eq!(character.roles, Roles::default());
        assert_eq!(character.gait(1.0, 1.0), None);
        assert_eq!(character.rate(stand, 1.0, 1.0), 1.0);
    }

    /// The roles come from the project's table, whatever it names its states: the player looks
    /// up no state by its name.
    #[test]
    fn the_roles_are_the_projects() {
        let states = States::new(
            "rest = \"stand\"\n[[state]]\nname = \"stand\"\nclips = [\"idle\"]\nloops = true\n\
             [[state]]\nname = \"stroll\"\nclips = [\"walk\"]\nloops = true\nrole = \"walk\"\n\
             [[state]]\nname = \"slump\"\nrole = \"on-origin\"\n",
        )
        .unwrap();
        let character = Character::new(TEST_FIGURE, None, &states).unwrap();
        let want = Roles {
            walk: states.get("stroll"),
            run: None,
            on_origin: states.get("slump"),
        };
        assert_eq!(character.roles, want);
        assert_eq!(character.gait(1.0, 1.0), states.get("stroll"));
    }

    /// The test model as a file to change: its JSON and its binary chunk.
    struct Glb {
        json: serde_json::Value,
        bin: Vec<u8>,
    }

    impl Glb {
        /// [`TEST_FIGURE`], with its lower bone named [`HIPS`], as a humanoid's root bone is.
        fn hipped() -> Self {
            let word = |at: usize| {
                let bytes: [u8; 4] = TEST_FIGURE[at..at + 4].try_into().unwrap();
                u32::from_le_bytes(bytes) as usize
            };
            let text = word(12);
            let json: &[u8] = &TEST_FIGURE[20..20 + text];
            let mut json: serde_json::Value = serde_json::from_slice(json).unwrap();
            let bin = 20 + text;
            let bin = TEST_FIGURE[bin + 8..bin + 8 + word(bin)].to_vec();
            json["nodes"][1]["name"] = HIPS.into();
            Self { json, bin }
        }

        /// Adds `bytes` as a buffer view, and gives its index.
        fn view(&mut self, bytes: &[u8]) -> usize {
            while !self.bin.len().is_multiple_of(4) {
                self.bin.push(0);
            }
            let views = self.json["bufferViews"].as_array_mut().unwrap();
            views.push(serde_json::json!({
                "buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len()
            }));
            self.bin.extend(bytes);
            views.len() - 1
        }

        /// Adds an accessor of floats, and gives its index.
        fn floats(&mut self, values: &[f32], kind: &str, count: usize) -> usize {
            let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            let view = self.view(&bytes);
            let mut accessor = serde_json::json!({
                "bufferView": view, "componentType": 5126, "count": count, "type": kind
            });
            if kind == "SCALAR" {
                let min = values.iter().copied().fold(f32::INFINITY, f32::min);
                let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                accessor["min"] = serde_json::json!([min]);
                accessor["max"] = serde_json::json!([max]);
            }
            let accessors = self.json["accessors"].as_array_mut().unwrap();
            accessors.push(accessor);
            accessors.len() - 1
        }

        /// One clip, `step`, that moves the hips along X through `xs` at `times`, in seconds.
        fn stepping(mut self, times: &[f32], xs: &[f32]) -> Self {
            let input = self.floats(times, "SCALAR", times.len());
            let values: Vec<f32> = xs.iter().flat_map(|&x| [x, 0.0, 0.0]).collect();
            let output = self.floats(&values, "VEC3", xs.len());
            self.json["animations"] = serde_json::json!([{
                "name": "step",
                "channels": [{ "sampler": 0, "target": { "node": 1, "path": "translation" } }],
                "samplers": [{ "input": input, "output": output, "interpolation": "LINEAR" }],
            }]);
            self
        }

        fn model(mut self) -> Model {
            while !self.bin.len().is_multiple_of(4) {
                self.bin.push(0);
            }
            self.json["buffers"] = serde_json::json!([{ "byteLength": self.bin.len() }]);
            let mut text = serde_json::to_vec(&self.json).unwrap();
            while !text.len().is_multiple_of(4) {
                text.push(b' ');
            }
            let word = |n: usize| u32::try_from(n).unwrap().to_le_bytes();
            let mut glb = vec![];
            glb.extend(b"glTF");
            glb.extend(2u32.to_le_bytes());
            glb.extend(word(12 + 8 + text.len() + 8 + self.bin.len()));
            glb.extend(word(text.len()));
            glb.extend(b"JSON");
            glb.extend(text);
            glb.extend(word(self.bin.len()));
            glb.extend(b"BIN\0");
            glb.extend(self.bin);
            Model::from_glb(&glb).unwrap()
        }
    }

    /// The test model with its lower bone as the hips, and these states beside its own `idle`.
    fn hipped(states: &str) -> (Character, States) {
        let states = States::new(&format!(
            "rest = \"idle\"\n[[state]]\nname = \"idle\"\nclips = [\"idle\"]\nloops = true\n{states}"
        ))
        .unwrap();
        let character = Character::of_model(Glb::hipped().model(), None, &states).unwrap();
        (character, states)
    }

    /// Where the hips are at `seconds` of clip `clip`.
    fn hips_at(model: &Model, clip: usize, seconds: f32) -> Vec3 {
        let hips = (model.nodes.iter()).position(|n| n.name.as_deref() == Some(HIPS));
        model.pose(Some(clip), seconds).locals[hips.unwrap()].translation
    }

    /// The game says where a character is, so a clip added in place doesn't carry it away: the
    /// hips stay where the clip starts them. Added otherwise, the same clip moves them a metre.
    #[test]
    fn in_place_keeps_the_hips_where_the_clip_starts_them() {
        let from = Glb::hipped()
            .stepping(&[0.0, 0.5, 1.0], &[0.3, 0.8, 1.3])
            .model();
        let states = "[[state]]\nname = \"shove\"\nclips = [\"shove\"]\n";
        for (in_place, moved) in [(true, 0.0), (false, 1.0)] {
            let (character, states) = hipped(states);
            let character = character
                .with_clip_of("shove", &from, None, in_place)
                .unwrap();
            let clip = character.clips.get(states.get("shove").unwrap()).unwrap();
            let seconds = character.model.clips[clip].seconds;
            let (start, end) = (
                hips_at(&character.model, clip, 0.0),
                hips_at(&character.model, clip, seconds),
            );
            assert!((start.x - 0.3).abs() < 1e-5, "{in_place}: {start:?}");
            assert!(
                (end.x - start.x - moved).abs() < 1e-5,
                "{in_place}: {start:?} {end:?}"
            );
            assert!((end.z - start.z).abs() < 1e-5);
        }
    }

    /// Down, the game puts the model on the ragdoll's pelvis, so the clip of the role `on-origin`
    /// keeps the hips on the standing origin, even where it starts them elsewhere.
    #[test]
    fn on_origin_keeps_the_hips_on_the_origin() {
        let from = Glb::hipped()
            .stepping(&[0.0, 0.5, 1.0], &[0.3, 1.0, 2.0])
            .model();
        let states = "[[state]]\nname = \"slump\"\nclips = [\"slump\"]\nrole = \"on-origin\"\n\
                      [[state]]\nname = \"shove\"\nclips = [\"shove\"]\n";
        let (character, states) = hipped(states);
        let character = character.with_clip_of("slump", &from, None, false).unwrap();
        let character = character.with_clip_of("shove", &from, None, false).unwrap();
        let clip = |name| character.clips.get(states.get(name).unwrap()).unwrap();
        let model = &character.model;
        for step in 0..=10u8 {
            let at = hips_at(model, clip("slump"), f32::from(step) / 10.0);
            assert!(at.x.abs() < 1e-5 && at.z.abs() < 1e-5, "{step}: {at:?}");
        }
        // Another role's clip goes where it goes.
        assert!((hips_at(model, clip("shove"), 1.0).x - 2.0).abs() < 1e-5);
    }

    /// Unity AI's clips start at 1/15 s. A walk that kept that held its first pose there each time
    /// round, so it starts at its first key. Another clip keeps its time.
    #[test]
    fn a_walk_starts_at_its_first_key() {
        let late = Glb::hipped()
            .stepping(&[1.0 / 15.0, 0.5, 1.0], &[0.0, 0.0, 0.0])
            .model();
        let states = "[[state]]\nname = \"stroll\"\nclips = [\"stroll\"]\nloops = true\nrole = \"walk\"\n\
                      [[state]]\nname = \"shove\"\nclips = [\"shove\"]\n";
        let (character, states) = hipped(states);
        let character = character
            .with_clip_of("stroll", &late, None, false)
            .unwrap();
        let character = character.with_clip_of("shove", &late, None, false).unwrap();
        let first = |name| {
            let clip =
                &character.model.clips[character.clips.get(states.get(name).unwrap()).unwrap()];
            let times = clip.channels.iter().map(|c| c.times[0]);
            (times.fold(f32::INFINITY, f32::min), clip.seconds)
        };
        let (start, seconds) = first("stroll");
        assert_eq!(start, 0.0);
        assert!((seconds - 14.0 / 15.0).abs() < 1e-5, "{seconds}");
        assert!((first("shove").0 - 1.0 / 15.0).abs() < 1e-6);
    }

    /// glTF's metallic-roughness picture reaches the renderer with the figure, and its factors,
    /// which default to 1.
    #[test]
    fn the_metallic_roughness_picture_reaches_the_figure() {
        let mut out = vec![];
        let mut encoder = png::Encoder::new(&mut out, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[0, 64, 255, 255, 0, 200, 0, 255])
            .unwrap();
        writer.finish().unwrap();
        let mut glb = Glb::hipped();
        let count = glb.json["accessors"][0]["count"].as_u64().unwrap() as usize;
        let uvs = glb.floats(&vec![0.5; 2 * count], "VEC2", count);
        let image = glb.view(&out);
        glb.json["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"] = uvs.into();
        glb.json["images"] = serde_json::json!([{ "bufferView": image, "mimeType": "image/png" }]);
        glb.json["textures"] = serde_json::json!([{ "source": 0 }]);
        glb.json["materials"][0]["pbrMetallicRoughness"]["metallicRoughnessTexture"] =
            serde_json::json!({ "index": 0 });
        let states =
            States::new("rest = \"idle\"\n[[state]]\nname = \"idle\"\nclips = [\"idle\"]\n")
                .unwrap();
        let character = Arc::new(Character::of_model(glb.model(), None, &states).unwrap());
        let picture = (character.model.parts[0].textures.metallic_roughness.clone())
            .map(|m| texture(m.image));
        assert!(picture.is_some());
        let posed = Posed {
            animator: Animator::new(states.rest(), 0),
            character,
            tick: 1,
            stretch: PLAIN,
            scale: 1.0,
            offset: Vec3::ZERO,
            ik: Ik::default(),
        };
        let figure = &posed.figures(Transform::default(), 1.0)[0];
        assert_eq!(figure.material, kepler_render::Material::metal(1.0));
        assert_eq!(figure.surface, picture);
    }

    /// A marker file beside an extra clip gives that clip its markers, and leaves the others'.
    #[test]
    fn a_marker_file_beside_an_extra_clip_changes_its_markers() {
        let text = r#"{ "markers": [{ "name": "head", "bone": "upper",
            "constraint": { "kind": "look", "target": "foe", "axis": [0, 0, 1] },
            "windows": [[0, 0.5]] }] }"#;
        let from = Model::from_glb(TEST_FIGURE).unwrap();
        let states = "[[state]]\nname = \"extra\"\nclips = [\"extra\"]\n";
        let names = |markers: Option<&str>| {
            let (character, states) = hipped(states);
            let character = character
                .with_clip_of("extra", &from, markers, false)
                .unwrap();
            let extra = character.clips.get(states.get("extra").unwrap()).unwrap();
            let of = |clip: usize| -> Vec<String> {
                (character.model.clips[clip].markers.iter())
                    .map(|m| m.name.clone())
                    .collect()
            };
            (of(extra), (0..extra).map(of).collect::<Vec<_>>())
        };
        let (plain, others) = names(None);
        let (marked, others_marked) = names(Some(text));
        assert!(!plain.contains(&"head".to_owned()), "{plain:?}");
        assert!(marked.contains(&"head".to_owned()), "{marked:?}");
        assert_eq!(others, others_marked);
        // A marker file that names no bone of the model is refused.
        let (character, _) = hipped(states);
        let wrong = r#"{ "markers": [{ "name": "a", "bone": "Tail" }] }"#;
        let said = character
            .with_clip_of("extra", &from, Some(wrong), false)
            .unwrap_err();
        assert!(said.contains("no bone Tail"), "{said}");
    }
}
