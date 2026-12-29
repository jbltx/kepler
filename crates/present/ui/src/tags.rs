//! UI in the world: health bars, names and speech bubbles that follow characters.
//!
//! A [`Tag`] is what a screen shows, a [`Shown`], at a point of the world, such as above a head.
//! Each frame [`Painter::paint_tags`](crate::Painter::paint_tags) projects the point with the
//! camera's [`View`] and puts the bottom middle of the tag there. [`Edges`] says what happens when
//! the point leaves the frame, and [`Occlusion`] what happens when a [`Thing`] stands between the
//! eye and the point.
//!
//! A tag's texts are drawn as they are. Nothing fills in `{values}` or reads markup, so a tag can
//! show words that a player sent.

use crate::show::Shown;
use kepler_math::Vec3;
use kepler_render::{Thing, View};

/// Nearer to the eye than this, in metres along the view, a point counts as behind it.
const BEHIND: f32 = 1e-4;

/// What a tag does when its point is off the frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edges {
    /// It goes off the frame with its point, and isn't drawn behind the eye.
    Hide,
    /// It stays on the frame, at least `margin` pixels of the document from its edges, on the side
    /// where its point is. Also when the point is behind the eye.
    Clamp { margin: f32 },
}

/// What a tag does when a thing stands between the eye and its point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Occlusion {
    /// It is drawn as if nothing were there.
    Ignore,
    /// It isn't drawn.
    Hide,
    /// It is drawn this opaque, from 0 to 1.
    Fade(f32),
}

/// What a screen shows, at a point of the world.
#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    /// The point that it follows. Put it outside the shape of its character, such as above its
    /// head, or the character hides its own tag.
    pub at: Vec3,
    /// How far above the point the bottom of the tag is, in pixels of the document.
    pub lift: f32,
    /// A text wraps to stay this narrow, in pixels of the document. Only a text without a width of
    /// its own does.
    pub wrap: f32,
    pub shown: Shown,
    pub edges: Edges,
    pub occlusion: Occlusion,
}

/// Where a tag is on a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// Left, top, right and bottom, in pixels from the top left of the frame.
    pub rect: [f32; 4],
    /// Where its point is on the frame, in pixels. Behind the eye, a point on the side of it.
    pub anchor: [f32; 2],
    /// From 0 to 1.
    pub opacity: f32,
    /// Whether the edges of the frame moved it away from its point.
    pub clamped: bool,
    /// How far its point is from the eye, along the view. Farther tags are drawn first.
    pub depth: f32,
}

/// Where a tag of `size` pixels goes on a frame of `frame` pixels. `None` if it isn't drawn.
pub(crate) fn place(
    tag: &Tag,
    size: [f32; 2],
    view: &View,
    occluders: &[Thing],
    frame: [u32; 2],
    scale: f32,
) -> Option<Placed> {
    if !tag.at.is_finite() {
        return None;
    }
    #[allow(clippy::cast_precision_loss)] // A frame is never 2^24 pixels wide.
    let [width, height] = frame.map(|side| side as f32);
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let [x, y, _, w] = clip(view.matrix(width / height), tag.at);
    let behind = w <= BEHIND;
    let anchor = if behind {
        if tag.edges == Edges::Hide {
            return None;
        }
        // Behind the eye, the projection is mirrored. The clip coordinates without the division
        // still point to its side. Far enough out that the clamp puts it on the edge.
        let way = [x, -y];
        let length = (way[0] * way[0] + way[1] * way[1]).sqrt();
        let way = if length > 0.0 {
            way.map(|v| v / length)
        } else {
            [0.0, 1.0]
        };
        let far = width + height;
        [width * 0.5 + way[0] * far, height * 0.5 + way[1] * far]
    } else {
        [(x / w + 1.0) * 0.5 * width, (1.0 - y / w) * 0.5 * height]
    };
    let [tag_width, tag_height] = size;
    let bottom = anchor[1] - tag.lift * scale;
    let mut rect = [
        anchor[0] - tag_width * 0.5,
        bottom - tag_height,
        anchor[0] + tag_width * 0.5,
        bottom,
    ];
    let mut clamped = behind;
    match tag.edges {
        Edges::Hide => {
            let outside = rect[2] <= 0.0 || rect[0] >= width || rect[3] <= 0.0 || rect[1] >= height;
            if outside {
                return None;
            }
        }
        Edges::Clamp { margin } => {
            let margin = margin * scale;
            // A tag larger than the frame keeps its left and top on it.
            let left = rect[0].min(width - margin - tag_width).max(margin);
            let top = rect[1].min(height - margin - tag_height).max(margin);
            clamped |= left != rect[0] || top != rect[1];
            rect = [left, top, left + tag_width, top + tag_height];
        }
    }
    let opacity = match tag.occlusion {
        Occlusion::Ignore => 1.0,
        Occlusion::Hide | Occlusion::Fade(_)
            if !occluders.iter().any(|t| t.blocks(view.eye, tag.at)) =>
        {
            1.0
        }
        Occlusion::Hide => return None,
        Occlusion::Fade(opacity) => opacity.clamp(0.0, 1.0),
    };
    Some(Placed {
        rect,
        anchor,
        opacity,
        clamped,
        depth: w,
    })
}

/// `m` by columns, as [`View::matrix`] gives it.
fn clip(m: [[f32; 4]; 4], p: Vec3) -> [f32; 4] {
    let p = [p.x, p.y, p.z, 1.0];
    std::array::from_fn(|row| (0..4).map(|column| m[column][row] * p[column]).sum())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WHITE;
    use kepler_math::{Quat, Transform};
    use kepler_render::Shape;

    const FRAME: [u32; 2] = [800, 600];
    const SIZE: [f32; 2] = [100.0, 40.0];

    fn view() -> View {
        View {
            eye: Vec3::new(0.0, 6.0, 10.0),
            target: Vec3::ZERO,
            angle: 1.0,
            to_sun: Vec3::Y,
            shadows: 10.0,
            sight: 100.0,
        }
    }

    fn tag(at: Vec3, edges: Edges, occlusion: Occlusion) -> Tag {
        Tag {
            at,
            lift: 10.0,
            wrap: 200.0,
            shown: Shown::text("Hi", 18.0, WHITE),
            edges,
            occlusion,
        }
    }

    fn placed(tag: &Tag, occluders: &[Thing]) -> Option<Placed> {
        place(tag, SIZE, &view(), occluders, FRAME, 1.0)
    }

    const CLAMP: Edges = Edges::Clamp { margin: 8.0 };

    #[test]
    fn a_tag_sits_on_its_point_wherever_the_point_goes() {
        let view = view();
        let m = view.matrix(800.0 / 600.0);
        for at in [
            Vec3::ZERO,
            Vec3::new(2.0, 1.0, -1.0),
            Vec3::new(-3.5, 2.2, 3.0),
            Vec3::new(0.3, 0.0, -8.0),
        ] {
            let [x, y, _, w] = clip(m, at);
            let want = [(x / w + 1.0) * 400.0, (1.0 - y / w) * 300.0];
            for scale in [1.0, 2.0] {
                let tag = tag(at, Edges::Hide, Occlusion::Ignore);
                let got = place(&tag, SIZE, &view, &[], FRAME, scale).unwrap();
                assert_eq!(got.anchor, want);
                let middle = (got.rect[0] + got.rect[2]) * 0.5;
                assert!((middle - want[0]).abs() < 1e-3, "{got:?}");
                assert!(
                    (got.rect[3] - (want[1] - 10.0 * scale)).abs() < 1e-3,
                    "{got:?}"
                );
                assert!((got.rect[2] - got.rect[0] - SIZE[0]).abs() < 1e-3);
                assert!((got.rect[3] - got.rect[1] - SIZE[1]).abs() < 1e-3);
                assert!(!got.clamped && got.opacity == 1.0);
            }
        }
        // Farther points are deeper.
        let near = placed(
            &tag(Vec3::new(0.0, 0.0, 5.0), Edges::Hide, Occlusion::Ignore),
            &[],
        );
        let far = placed(
            &tag(Vec3::new(0.0, 0.0, -5.0), Edges::Hide, Occlusion::Ignore),
            &[],
        );
        assert!(near.unwrap().depth < far.unwrap().depth);
    }

    #[test]
    fn off_the_frame_a_tag_hides_or_stays_on_the_edge() {
        let right = Vec3::new(40.0, 0.0, 0.0);
        assert_eq!(
            placed(&tag(right, Edges::Hide, Occlusion::Ignore), &[]),
            None
        );
        let kept = placed(&tag(right, CLAMP, Occlusion::Ignore), &[]).unwrap();
        assert_eq!(kept.rect[2], 800.0 - 8.0);
        assert!(kept.clamped && kept.anchor[0] > 800.0);
        // Only the side that left moves.
        let up = placed(
            &tag(Vec3::new(0.0, 60.0, 0.0), CLAMP, Occlusion::Ignore),
            &[],
        )
        .unwrap();
        assert_eq!(up.rect[1], 8.0);
        assert!((up.rect[0] + up.rect[2] - 800.0).abs() < 1.0, "{up:?}");
        // Halfway out, a hidden tag is still drawn where it is.
        let edge = Vec3::new(8.8, 0.0, 0.0);
        let half = placed(&tag(edge, Edges::Hide, Occlusion::Ignore), &[]).unwrap();
        assert!(half.rect[0] < 800.0 && half.rect[2] > 800.0, "{half:?}");
    }

    #[test]
    fn behind_the_eye_a_clamped_tag_is_on_the_side_of_its_point() {
        let behind_left = Vec3::new(-30.0, 6.0, 20.0);
        assert_eq!(
            placed(&tag(behind_left, Edges::Hide, Occlusion::Ignore), &[]),
            None
        );
        let left = placed(&tag(behind_left, CLAMP, Occlusion::Ignore), &[]).unwrap();
        assert_eq!(left.rect[0], 8.0);
        assert!(left.clamped);
        let behind_right = Vec3::new(30.0, 6.0, 20.0);
        let right = placed(&tag(behind_right, CLAMP, Occlusion::Ignore), &[]).unwrap();
        assert_eq!(right.rect[2], 800.0 - 8.0);
    }

    #[test]
    fn a_thing_between_the_eye_and_the_point_hides_or_fades_the_tag() {
        let wall = Thing {
            shape: Shape::Box {
                half: Vec3::new(3.0, 3.0, 0.2),
            },
            at: Transform {
                position: Vec3::new(0.0, 1.0, 4.0),
                rotation: Quat::IDENTITY,
            },
            color: [0; 3],
            squares: false,
            material: kepler_render::Material::PLAIN,
            glow: 0.0,
        };
        let behind_wall = Vec3::new(0.0, 0.5, 0.0);
        let aside = Vec3::new(6.0, 0.5, 0.0);
        let walls = [wall];
        let hide = |at| placed(&tag(at, Edges::Hide, Occlusion::Hide), &walls);
        assert_eq!(hide(behind_wall), None);
        assert!(hide(aside).is_some());
        let fade = |at| placed(&tag(at, Edges::Hide, Occlusion::Fade(0.3)), &walls);
        assert_eq!(fade(behind_wall).unwrap().opacity, 0.3);
        assert_eq!(fade(aside).unwrap().opacity, 1.0);
        let ignore = placed(&tag(behind_wall, Edges::Hide, Occlusion::Ignore), &walls);
        assert_eq!(ignore.unwrap().opacity, 1.0);
    }

    #[test]
    fn a_point_that_is_no_number_shows_nothing() {
        let nan = Vec3::new(f32::NAN, 0.0, 0.0);
        assert_eq!(placed(&tag(nan, CLAMP, Occlusion::Ignore), &[]), None);
        let tag = tag(Vec3::ZERO, CLAMP, Occlusion::Ignore);
        assert_eq!(place(&tag, SIZE, &view(), &[], [0, 600], 1.0), None);
    }
}
