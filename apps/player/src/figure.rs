//! Characters as skinned models: the clip follows what each does in the game. Only the picture
//! knows a pose, so no model can change a state hash.

use kepler_anim::{
    Animator, Clips, Doing, Ik, Image, Map, Matrix, Mode, Model, Pose, Skinned, States, TEST_FIGURE,
};
use kepler_math::{Quat, Transform, Vec3};
use kepler_render::{Figure, Filter, Sampling, Samplings, Skin, Texture, Topology, Wrap};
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
    /// How tall it stands, as a part of the height of its shape in the game.
    pub size: f32,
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
            size: 1.0,
            walk_stride: None,
            run_stride: None,
        };
        character.measure_strides();
        Ok(character)
    }

    /// Metres for each unit of the model: as tall as `shape`, or a part of that.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn scale(&self, shape: &kepler_physics::Shape) -> f32 {
        let &kepler_physics::Shape::Capsule { half, radius } = shape else {
            unreachable!("everybody in arena is a capsule");
        };
        self.size * 2.0 * (half + radius) / self.height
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

    /// Adds the first clip of `glb`, a file with the same bones, as `name`. See
    /// the project's `states.toml` for the names that each state plays. `markers` is the text of the
    /// marker file beside `glb`, as in [`Character::new`]. With `in_place`, the hips stay
    /// where the clip starts them across the floor, because the game says where a character is.
    /// The clip of [`Roles::on_origin`] always keeps them on the standing origin, where the
    /// ragdoll's pelvis is.
    ///
    /// # Errors
    /// If the engine can't read `glb` or `markers`, or `glb` has no clip for these bones.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_clip(
        self,
        name: &str,
        glb: &[u8],
        markers: Option<&str>,
        in_place: bool,
    ) -> Result<Self, String> {
        let from = Model::from_glb(glb).map_err(|e| e.to_string())?;
        self.with_clip_of(name, &from, markers, in_place)
    }

    /// As [`Character::with_clip`], for a file that is read already, such as a `.gltf` file.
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

#[cfg(not(target_arch = "wasm32"))]
pub use sample::Characters;

/// The models of the sample's characters, in the native program only (#1014).
#[cfg(not(target_arch = "wasm32"))]
mod sample {
    use super::Character;
    use std::sync::Arc;

    // `MARKERS`, which `build.rs` writes. A marker file is beside the model file that it marks:
    // `hero.glb` has `hero.glb.markers.json`.
    include!(concat!(env!("OUT_DIR"), "/markers.rs"));

    /// The text of the marker file beside `file`, a model of `games/arena/models`.
    pub(super) fn markers(file: &str) -> Option<&'static str> {
        MARKERS
            .iter()
            .find(|(f, _)| *f == file)
            .map(|(_, text)| *text)
    }

    /// A file of `games/arena/models`, by its name, in the program, as a browser has no folder to read.
    macro_rules! model {
        ($name:literal) => {
            (
                $name,
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../games/arena/models/",
                    $name
                )) as &[u8],
            )
        };
    }

    /// The name of a model file and its bytes.
    type File = (&'static str, &'static [u8]);

    /// A model, and for each other clip its name, its file, and whether it stays in place.
    type Files = (File, [(&'static str, File, bool); 5]);

    /// Arena's hero and goblin: a model with its idle clip, then a file for each other clip, by the
    /// name that its `states.toml` knows, and whether it stays in place. They were made with Unity
    /// AI: the `.unityai.json` beside each file says how. The clip files have a fix for Z up baked in.
    pub(super) const HERO: Files = (
        model!("hero-idle.glb"),
        [
            ("walk", model!("hero-casual-walk-inplace-yup.glb"), false),
            ("run", model!("hero-run-inplace-yup.glb"), false),
            ("cast", model!("hero-charged-spell-cast-yup.glb"), false),
            // It steps back about a metre.
            ("hit", model!("hero-hit-reaction-yup.glb"), true),
            ("down", model!("hero-knock-down-yup.glb"), false),
        ],
    );
    pub(super) const GOBLIN: Files = (
        model!("goblin-idle.glb"),
        [
            (
                "walk",
                model!("goblin-slow-orc-walk-inplace-yup.glb"),
                false,
            ),
            ("run", model!("goblin-run-inplace-yup.glb"), false),
            ("claw", model!("goblin-punch-combo-yup.glb"), false),
            ("hit", model!("goblin-hit-reaction-yup.glb"), true),
            ("down", model!("goblin-dead-yup.glb"), false),
        ],
    );
    /// The goblin model is as tall as the hero's, and the goblin smaller.
    const GOBLIN_SIZE: f32 = 0.6;

    /// The models of the sample's characters.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Characters {
        pub hero: Arc<Character>,
        pub goblin: Arc<Character>,
    }

    impl Characters {
        /// The same model for everybody.
        pub fn all(character: Character) -> Self {
            let character = Arc::new(character);
            Self {
                hero: character.clone(),
                goblin: character,
            }
        }

        /// The model of a player or of somebody else.
        pub fn of(&self, actor: &kepler_arena::Actor) -> &Arc<Character> {
            if actor.is_player {
                &self.hero
            } else {
                &self.goblin
            }
        }

        /// The model of the tests, a box of two bones.
        #[cfg(test)]
        pub fn test() -> Self {
            let character = Character::new(kepler_anim::TEST_FIGURE, None, &crate::arena::states());
            Self::all(character.expect("the test model loads"))
        }

        /// Arena's own hero and goblin, with their clips and the marker files beside them.
        pub fn arena() -> Self {
            Self::arena_with(markers)
        }

        /// Arena's hero and goblin, with `markers` giving the text of the marker file beside a model
        /// file, by its name.
        pub(super) fn arena_with<'a>(markers: impl Fn(&str) -> Option<&'a str>) -> Self {
            let states = crate::arena::states();
            let load = |((file, glb), clips): Files| {
                let mut character = Character::new(glb, markers(file), &states)?;
                // Its one clip is the idle one, named `Armature|Idle|baselayer`. The clips that
                // follow find it by its name.
                let idle = character.model.clips.first_mut().ok_or("no idle clip")?;
                idle.name = "idle".into();
                for (name, (file, glb), in_place) in clips {
                    character = character
                        .with_clip(name, glb, markers(file), in_place)
                        .map_err(|e| format!("{name}: {e}"))?;
                }
                Ok::<_, String>(character)
            };
            let hero = load(HERO).expect("arena's hero loads");
            let goblin = Character {
                size: GOBLIN_SIZE,
                ..load(GOBLIN).expect("arena's goblin loads")
            };
            Self {
                hero: Arc::new(hero),
                goblin: Arc::new(goblin),
            }
        }
    }
}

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
        let pose = self.pose(at, part);
        let rigs = c.model.rig(&pose);
        let stretch = Matrix::from_trs(Vec3::ZERO, Quat::IDENTITY, self.stretch);
        (c.model.parts.iter().zip(&c.meshes).zip(rigs))
            .map(|((part, mesh), rig)| {
                let (positions, normals) = match rig.morphed {
                    Some((p, n)) => (p.into(), n.into()),
                    None => (mesh.positions.clone(), mesh.normals.clone()),
                };
                let skin = Skin {
                    joints: mesh.joints.clone(),
                    weights: mesh.weights.clone(),
                    matrices: (rig.matrices.iter()).map(|m| (stretch * *m).0).collect(),
                };
                Figure {
                    positions,
                    normals,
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
    use super::sample::*;
    use super::*;
    use crate::arena::named;
    use std::collections::BTreeSet;

    /// Each frame sends the joints alone: the mesh is the same `Arc` as before, and the card
    /// moves it where the processor would.
    #[test]
    fn a_figure_keeps_its_mesh_and_sends_only_its_joints() {
        let character = Characters::test().hero;
        let posed = |tick| Posed {
            character: character.clone(),
            animator: Animator::new(named().walk, 0),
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

    /// The project's `states.toml` picks the clips that the engine's fixed table picked before
    /// the states were the project's own, the same of them loop, and its roles are the walk, the
    /// run and the fall.
    #[test]
    fn the_projects_states_pick_the_clips_they_did_before_they_were_its_own() {
        let characters = Characters::arena();
        for (who, character, cast) in [
            ("player", &characters.hero, "cast"),
            ("other", &characters.goblin, "claw"),
        ] {
            let states = character.clips.states();
            let roles = Roles {
                walk: states.get("walk"),
                run: states.get("run"),
                on_origin: states.get("down"),
            };
            assert_eq!(character.roles, roles, "{who}");
            let model = &character.model;
            let picks: Vec<_> = (states.iter())
                .map(|d| {
                    let own = character.clips.has(d).then(|| character.clips.get(d));
                    (
                        states.name(d),
                        own.flatten().map(|c| model.clips[c].name.as_str()),
                    )
                })
                .collect();
            assert_eq!(
                picks,
                [
                    ("down", Some("down")),
                    ("hit", Some("hit")),
                    ("cast", Some(cast)),
                    ("walk", Some("walk")),
                    ("run", Some("run")),
                    ("rise", None),
                    ("idle", Some("idle")),
                ],
                "{who}"
            );
            let loops: Vec<_> = (model.clips.iter())
                .filter(|c| c.loops)
                .map(|c| c.name.as_str())
                .collect();
            assert_eq!(loops, ["idle", "walk", "run"], "{who}");
        }
    }

    #[test]
    fn arenas_characters_have_a_clip_for_each_doing_and_textures() {
        let characters = Characters::arena();
        for (name, character) in [("hero", &characters.hero), ("goblin", &characters.goblin)] {
            let all = [
                named().idle,
                named().walk,
                named().run,
                named().cast,
                named().hit,
                named().down,
            ];
            let clips: BTreeSet<_> = all.iter().map(|d| character.clips.get(*d)).collect();
            assert_eq!(clips.len(), all.len(), "{name}: {clips:?}");
            assert!(clips.iter().all(Option::is_some), "{name}");
            let part = &character.model.parts[0];
            assert!(part.textures.base_color.is_some() && part.textures.normal.is_some());
            // Generated at about 1.7 m.
            assert!(
                (1.5..1.9).contains(&character.height),
                "{name}: {}",
                character.height
            );
        }
        assert_eq!((characters.hero.size, characters.goblin.size), (1.0, 0.6));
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

    /// glTF's metallic-roughness picture and factors reach the renderer.
    #[test]
    fn arenas_figures_carry_their_metallic_roughness() {
        let hero = Characters::arena().hero;
        let part = &hero.model.parts[0];
        let picture = part
            .textures
            .metallic_roughness
            .clone()
            .map(|m| texture(m.image));
        assert!(picture.is_some());
        let posed = Posed {
            character: hero.clone(),
            animator: Animator::new(named().idle, 0),
            tick: 1,
            stretch: PLAIN,
            scale: 1.0,
            offset: Vec3::ZERO,
            ik: Ik::default(),
        };
        let figure = &posed.figures(Transform::default(), 1.0)[0];
        // Its material has no factors, and glTF's defaults are 1.
        assert_eq!(figure.material, kepler_render::Material::metal(1.0));
        assert_eq!(figure.surface, picture);
    }

    /// The game says where a character is, so a hit doesn't step it back.
    #[test]
    fn the_hips_stay_in_place_when_hit() {
        let hero = Characters::arena().hero;
        let hips = hero
            .model
            .nodes
            .iter()
            .position(|n| n.name.as_deref() == Some(HIPS));
        let hips = hips.unwrap();
        let clip = hero.clips.get(named().hit);
        let seconds = clip.map(|c| hero.model.clips[c].seconds).unwrap();
        let at = |s| hero.model.pose(clip, s).locals[hips].translation;
        let (start, end) = (at(0.0), at(seconds));
        assert_eq!((start.x, start.z), (end.x, end.z));
        // Without the fix it steps back about a metre.
        let raw = Model::from_glb(HERO.1[3].1.1).unwrap();
        let moved = raw.pose(Some(0), seconds).locals[hips].translation
            - raw.pose(Some(0), 0.0).locals[hips].translation;
        assert!(moved.length() > 0.5, "{moved:?}");
    }

    /// Down, the game puts the model on the ragdoll's pelvis, so the clip mustn't carry it away.
    #[test]
    fn the_hips_stay_on_the_origin_when_down() {
        let hips = |model: &Model| {
            let mut nodes = model.nodes.iter();
            nodes.position(|n| n.name.as_deref() == Some(HIPS)).unwrap()
        };
        let characters = Characters::arena();
        for (name, character) in [("hero", &characters.hero), ("goblin", &characters.goblin)] {
            let model = &character.model;
            let clip = character.clips.get(named().down);
            let seconds = clip.map(|c| model.clips[c].seconds).unwrap();
            for step in 0..=100u8 {
                let s = seconds * f32::from(step) / 100.0;
                let at = model.pose(clip, s).locals[hips(model)].translation;
                assert!(at.x.abs() < 0.01 && at.z.abs() < 0.01, "{name} {s}: {at:?}");
            }
        }
        // Without the fix the character ends about 2 m away.
        let raw = Model::from_glb(HERO.1[4].1.1).unwrap();
        let seconds = raw.clips[0].seconds;
        let end = raw.pose(Some(0), seconds).locals[hips(&raw)].translation;
        assert!(Vec3::new(end.x, 0.0, end.z).length() > 1.0, "{end:?}");
    }

    /// A marker file beside a clip changes what the player and `--marks` see.
    #[test]
    fn a_marker_file_beside_a_clip_changes_its_markers() {
        let walk = HERO.1[0].1.0;
        let rows = |characters: &Characters| {
            let rows = crate::marks::rows(characters);
            let walk = rows
                .iter()
                .filter(|r| r.character == "hero" && r.clip == "walk");
            walk.map(|r| r.marker.clone()).collect::<Vec<_>>()
        };
        let before = rows(&Characters::arena_with(|_| None));
        let foot = before.first().expect("the walk has planted feet").clone();
        let text = format!(
            r#"{{ "markers": [
                {{ "name": "{foot}", "windows": [] }},
                {{ "name": "hand", "bone": "RightHand",
                   "constraint": {{ "kind": "reach", "target": "foe", "within": 0.1 }},
                   "windows": [[0, 0.5]] }}
            ] }}"#
        );
        let marked = Characters::arena_with(|file| (file == walk).then_some(text.as_str()));
        let after = rows(&marked);
        assert!(!after.contains(&foot), "{after:?}");
        assert!(after.contains(&"hand".to_owned()), "{after:?}");
        // The other clips keep theirs.
        let others = |c: &Characters| {
            let rows = crate::marks::rows(c);
            rows.into_iter()
                .filter(|r| r.clip != "walk")
                .map(|r| (r.character, r.clip, r.marker))
                .collect::<Vec<_>>()
        };
        assert_eq!(others(&marked), others(&Characters::arena_with(|_| None)));
    }

    /// A marker file must mark a file that the sample loads, or it changes nothing without a word.
    #[test]
    fn each_marker_file_marks_a_file_of_arena() {
        let files: Vec<_> = [HERO, GOBLIN]
            .iter()
            .flat_map(|(model, clips)| std::iter::once(model.0).chain(clips.iter().map(|c| c.1.0)))
            .collect();
        for (file, _) in MARKERS {
            assert!(files.contains(file), "{file}.markers.json");
        }
    }

    /// At the sample's speeds both run, and the walk is only for slow steps.
    #[test]
    fn arenas_characters_run_at_their_speed_and_walk_when_slow() {
        let characters = Characters::arena();
        for (name, character, speed) in [
            ("hero", &characters.hero, kepler_arena::WALK_SPEED),
            ("goblin", &characters.goblin, 3.0),
        ] {
            let scale = character.scale(&kepler_arena::BODY);
            let from = character.run_from(scale).unwrap();
            assert!(from < speed, "{name}: {from}");
            assert_eq!(character.gait(speed, scale), Some(named().run), "{name}");
            assert_eq!(
                character.gait(from * 0.9, scale),
                Some(named().walk),
                "{name}"
            );
            // There both play as far from rate 1.
            let walk = character.rate(named().walk, from, scale);
            let run = character.rate(named().run, from, scale);
            assert!((walk * run - 1.0).abs() < 1e-3, "{name}: {walk} {run}");
        }
        // Without a run clip it walks at any speed.
        let test = Characters::test().hero;
        assert_eq!(test.run_from(1.0), None);
        assert_eq!(test.gait(100.0, 1.0), Some(named().walk));
    }

    /// Unity AI's clips start at 1/15 s. A walk or a run that kept that held its first pose there
    /// each time round.
    #[test]
    fn the_walk_and_the_run_start_at_their_first_key() {
        let first = |model: &Model, clip: usize| {
            let times = model.clips[clip].channels.iter().map(|c| c.times[0]);
            times.fold(f32::INFINITY, f32::min)
        };
        let characters = Characters::arena();
        for character in [&characters.hero, &characters.goblin] {
            for doing in [named().walk, named().run] {
                let clip = character.clips.get(doing).unwrap();
                assert_eq!(first(&character.model, clip), 0.0, "{doing:?}");
            }
        }
        let raw = Model::from_glb(HERO.1[1].1.1).unwrap();
        assert!(first(&raw, 0) > 0.06);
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
}
