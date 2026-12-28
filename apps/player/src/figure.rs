//! Characters as skinned models: the clip follows what each does in the game. Only the picture
//! knows a pose, so no model can change a state hash.

use kepler_anim::{Animator, Clips, Doing, Image, Model, TEST_FIGURE};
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
}

impl Character {
    /// # Errors
    /// If the engine can't read `glb`, or it has no triangles.
    pub fn new(glb: &[u8]) -> Result<Self, String> {
        let model = Model::from_glb(glb).map_err(|e| e.to_string())?;
        let (low, high) = model.bounds().ok_or("the model has no triangles")?;
        let height = high.y - low.y;
        if height <= 0.0 || !height.is_finite() {
            return Err("the model has no height".into());
        }
        Ok(Self {
            clips: Clips::new(&model),
            model,
            feet: low.y,
            height,
        })
    }
}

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

    /// The model of the tests, a box of two bones, until the real ones come.
    pub fn test() -> Self {
        Self::all(Character::new(TEST_FIGURE).expect("the test model loads"))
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
    fn a_model_without_triangles_is_refused() {
        assert!(Character::new(b"glTF").is_err());
        let character = Character::new(TEST_FIGURE).unwrap();
        assert_eq!((character.feet, character.height), (0.0, 2.0));
    }
}
