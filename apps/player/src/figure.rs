//! Characters as skinned models: the clip follows what each does in the game. Only the picture
//! knows a pose, so no model can change a state hash.

use kepler_anim::{Animator, Clips, Doing, Image, Model, Path, TEST_FIGURE};
use kepler_math::{Transform, Vec3};
use kepler_render::{Figure, Texture};
use std::sync::Arc;

/// A model and the clip of each [`Doing`], loaded once.
#[derive(Debug, PartialEq)]
pub struct Character {
    pub model: Model,
    pub clips: Clips,
    /// The lowest and the highest point of the model at rest, on Y.
    pub feet: f32,
    pub height: f32,
    /// How tall it stands, as a part of the height of its shape in the game.
    pub size: f32,
    /// How fast the floor goes under the planted feet of its walk, in units of the model for each
    /// second of the clip. See [`Model::stride_speed`].
    pub stride: Option<f32>,
}

impl Character {
    /// `markers` is the text of the marker file beside `glb`, which changes the markers of its
    /// first clip. See [`Model::mark`].
    ///
    /// # Errors
    /// If the engine can't read `glb` or `markers`, or `glb` has no triangles.
    pub fn new(glb: &[u8], markers: Option<&str>) -> Result<Self, String> {
        let mut model = Model::from_glb(glb).map_err(|e| e.to_string())?;
        for clip in 0..model.clips.len() {
            let markers = if clip == 0 { markers } else { None };
            model.mark(clip, markers).map_err(|e| e.to_string())?;
        }
        let (low, high) = model.bounds().ok_or("the model has no triangles")?;
        let height = high.y - low.y;
        if height <= 0.0 || !height.is_finite() {
            return Err("the model has no height".into());
        }
        let mut character = Self {
            clips: Clips::new(&model),
            model,
            feet: low.y,
            height,
            size: 1.0,
            stride: None,
        };
        character.stride = character.walk_stride();
        Ok(character)
    }

    /// Metres for each unit of the model: as tall as `shape`, or a part of that.
    pub fn scale(&self, shape: &kepler_physics::Shape) -> f32 {
        let &kepler_physics::Shape::Capsule { half, radius } = shape else {
            unreachable!("everybody in arena is a capsule");
        };
        self.size * 2.0 * (half + radius) / self.height
    }

    fn walk_stride(&self) -> Option<f32> {
        self.model.stride_speed(self.clips.get(Doing::Walking)?)
    }

    /// The rate at which its walk plays while it goes `speed` metres in a second at `scale` metres
    /// for each unit of the model, so that its planted feet stay put. 1 without planted feet.
    pub fn walk_rate(&self, speed: f32, scale: f32) -> f32 {
        match self.stride {
            Some(stride) if speed > 0.0 && scale > 0.0 => speed / (scale * stride),
            _ => 1.0,
        }
    }

    /// Adds the first clip of `glb`, a file with the same bones, as `name`. See
    /// [`kepler_anim::CLIPS`] for the names that a [`Doing`] plays. `markers` is the text of the
    /// marker file beside `glb`, as in [`Character::new`]. With `in_place`, the hips stay
    /// where the clip starts them across the floor, because the game says where a character is.
    /// The clip of [`Doing::Down`] always keeps them on the standing origin, where the ragdoll's
    /// pelvis is.
    ///
    /// # Errors
    /// If the engine can't read `glb` or `markers`, or `glb` has no clip for these bones.
    pub fn with_clip(
        mut self,
        name: &str,
        glb: &[u8],
        markers: Option<&str>,
        in_place: bool,
    ) -> Result<Self, String> {
        let from = Model::from_glb(glb).map_err(|e| e.to_string())?;
        let clip = self
            .model
            .add_clip(&from, 0, name)
            .map_err(|e| e.to_string())?;
        if in_place {
            self.model.hold_in_place(clip, HIPS);
        }
        self.clips = Clips::new(&self.model);
        if self.clips.get(Doing::Down) == Some(clip) {
            self.hold_on_origin(clip);
        }
        // After the fixes above, which move the feet.
        self.model.mark(clip, markers).map_err(|e| e.to_string())?;
        self.stride = self.walk_stride();
        Ok(self)
    }

    /// Keeps the hips of clip `clip` on the standing origin along X and Z. A clip that ends down
    /// may fall a metre or two away, but down the game puts the model on the ragdoll's pelvis.
    fn hold_on_origin(&mut self, clip: usize) {
        self.model.hold_in_place(clip, HIPS);
        let nodes = &self.model.nodes;
        let channels = self.model.clips[clip].channels.iter_mut();
        let hips = channels
            .filter(|c| c.path == Path::Translation && nodes[c.node].name.as_deref() == Some(HIPS));
        for channel in hips {
            // Each key now holds the first one's X and Z, and tangents hold zero.
            for v in &mut channel.values {
                v[0] = 0.0;
                v[2] = 0.0;
            }
        }
    }
}

/// The root bone of a humanoid skeleton, as Unity names it.
const HIPS: &str = "Hips";

/// The end of the name of a marker file, beside the model file that it marks: `hero.glb` has
/// `hero.glb.markers.json`.
pub const MARKERS_SUFFIX: &str = ".markers.json";

// `MARKERS`, which `build.rs` writes.
include!(concat!(env!("OUT_DIR"), "/markers.rs"));

/// The text of the marker file beside `file`, a model of `games/arena/models`.
fn markers(file: &str) -> Option<&'static str> {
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
type Files = (File, [(&'static str, File, bool); 4]);

/// Arena's hero and goblin: a model with its idle clip, then a file for each other clip, by the
/// name that [`kepler_anim::CLIPS`] knows, and whether it stays in place. They were made with Unity
/// AI: the `.unityai.json` beside each file says how. The clip files have a fix for Z up baked in.
const HERO: Files = (
    model!("hero-idle.glb"),
    [
        ("walk", model!("hero-casual-walk-inplace-yup.glb"), false),
        ("cast", model!("hero-charged-spell-cast-yup.glb"), false),
        // It steps back about a metre.
        ("hit", model!("hero-hit-reaction-yup.glb"), true),
        ("down", model!("hero-knock-down-yup.glb"), false),
    ],
);
const GOBLIN: Files = (
    model!("goblin-idle.glb"),
    [
        (
            "walk",
            model!("goblin-slow-orc-walk-inplace-yup.glb"),
            false,
        ),
        ("claw", model!("goblin-punch-combo-yup.glb"), false),
        ("hit", model!("goblin-hit-reaction-yup.glb"), true),
        ("down", model!("goblin-dead-yup.glb"), false),
    ],
);
/// The goblin model is as tall as the hero's, and the goblin smaller.
const GOBLIN_SIZE: f32 = 0.6;

/// The models of arena's characters.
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
    pub fn test() -> Self {
        Self::all(Character::new(TEST_FIGURE, None).expect("the test model loads"))
    }

    /// Arena's own hero and goblin, with their clips and the marker files beside them.
    pub fn arena() -> Self {
        Self::arena_with(markers)
    }

    /// Arena's hero and goblin, with `markers` giving the text of the marker file beside a model
    /// file, by its name.
    fn arena_with<'a>(markers: impl Fn(&str) -> Option<&'a str>) -> Self {
        let load = |((file, glb), clips): Files| {
            let mut character = Character::new(glb, markers(file))?;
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
    /// From the place of the [`Seen`] to that of the model.
    ///
    /// [`Seen`]: crate::show::Seen
    pub offset: Vec3,
}

impl Posed {
    /// Its parts, `part` of the way from the tick before to this one, as the rest of the picture.
    pub fn figures(&self, at: Transform, part: f32) -> Vec<Figure> {
        let at = Transform {
            position: at.position + self.offset,
            ..at
        };
        let c = &self.character;
        let before = self.tick.saturating_sub(1);
        let (clip, seconds) = self.animator.time(&c.model, &c.clips, before, part);
        let pose = c.model.pose(clip, seconds);
        c.model
            .skin(&pose)
            .into_iter()
            .map(|s| Figure {
                at,
                scale: self.scale,
                positions: s.positions,
                normals: s.normals,
                indices: s.indices,
                color: s.color,
                uvs: s.uvs,
                base_color: s.textures.base_color.map(texture),
                normal: s.textures.normal.map(texture),
            })
            .collect()
    }
}

/// The same bytes, so that the renderer sends them once.
fn texture(image: Image) -> Texture {
    Texture {
        size: [image.width, image.height],
        rgba: image.rgba,
    }
}

/// What the test model does in turn, a second each, until it is down.
const TURNS: [Doing; 5] = [
    Doing::Idle,
    Doing::Walking,
    Doing::Casting,
    Doing::Hit,
    Doing::Down,
];

/// A hash of the skinned test model at each of these ticks, while it does each [`Doing`] in turn.
/// Native and wasm builds must give the same.
pub fn digests(ticks: u64) -> Vec<u64> {
    let character = Characters::test().hero;
    let mut animator = Animator::new(Doing::Idle, 0);
    (1..=ticks)
        .map(|tick| {
            let turn =
                usize::try_from(tick / 60).map_or(TURNS.len() - 1, |t| t.min(TURNS.len() - 1));
            animator.update(TURNS[turn], tick);
            let posed = Posed {
                character: character.clone(),
                animator,
                tick,
                scale: 1.0,
                offset: Vec3::ZERO,
            };
            // FNV-1a over the bits of each position and normal.
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for figure in posed.figures(Transform::default(), 1.0) {
                let numbers = figure.positions.iter().chain(&figure.normals);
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
    use std::collections::BTreeSet;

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

    #[test]
    fn arenas_characters_have_a_clip_for_each_doing_and_textures() {
        let characters = Characters::arena();
        for (name, character) in [("hero", &characters.hero), ("goblin", &characters.goblin)] {
            let all = [
                Doing::Idle,
                Doing::Walking,
                Doing::Casting,
                Doing::Hit,
                Doing::Down,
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
        let clip = hero.clips.get(Doing::Hit);
        let seconds = clip.map(|c| hero.model.clips[c].seconds).unwrap();
        let at = |s| hero.model.pose(clip, s).locals[hips].translation;
        let (start, end) = (at(0.0), at(seconds));
        assert_eq!((start.x, start.z), (end.x, end.z));
        // Without the fix it steps back about a metre.
        let raw = Model::from_glb(HERO.1[2].1.1).unwrap();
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
            let clip = character.clips.get(Doing::Down);
            let seconds = clip.map(|c| model.clips[c].seconds).unwrap();
            for step in 0..=100u8 {
                let s = seconds * f32::from(step) / 100.0;
                let at = model.pose(clip, s).locals[hips(model)].translation;
                assert!(at.x.abs() < 0.01 && at.z.abs() < 0.01, "{name} {s}: {at:?}");
            }
        }
        // Without the fix the hero ends about 2 m away.
        let raw = Model::from_glb(HERO.1[3].1.1).unwrap();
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

    /// A marker file must mark a file that arena loads, or it changes nothing without a word.
    #[test]
    fn each_marker_file_marks_a_file_of_arena() {
        let files: Vec<_> = [HERO, GOBLIN]
            .iter()
            .flat_map(|(model, clips)| std::iter::once(model.0).chain(clips.iter().map(|c| c.1.0)))
            .collect();
        for (file, _) in MARKERS {
            assert!(files.contains(file), "{file}{MARKERS_SUFFIX}");
        }
    }

    #[test]
    fn a_model_without_triangles_is_refused() {
        assert!(Character::new(b"glTF", None).is_err());
        let character = Character::new(TEST_FIGURE, None).unwrap();
        assert_eq!((character.feet, character.height), (0.0, 2.0));
    }
}
