//! Shadows for every kind of light, in one atlas shared by all of them.
//!
//! Each light that casts shadows needs views, which the frame draws depth into: [`CASCADES`]
//! for a parallel light and the sun, six faces of a cube for a bulb, and one for a spot up to
//! [`WIDEST_SPOT`]. Each view gets a square tile of the atlas: pages of [`ATLAS`] texels on a
//! side. A [`ShadowBudget`] caps the views a frame draws and the pages they share.
//!
//! [`Plan`] picks the lights and sizes their tiles, the same in Rust as the renderer does, so a
//! scene can check what its budget gives without a graphics card.
//!
//! - The sun comes first, when it is above the horizon, then each parallel light that casts shadows, in their order, then the
//!   lamps the view sees, the largest first: those whose reach looks largest from the eye.
//! - A light that doesn't fit in what is left of the budget of views casts none, and the next one
//!   may.
//! - Cascades want [`LARGEST`] tiles, a lamp less the smaller it looks. While the tiles don't fit
//!   in the pages, the last light with a tile above [`SMALLEST`] gets half of it.
//!
//! Cascades are stable: each is a sphere around its share of the view, so it doesn't change size
//! as the view turns, and its middle moves in whole texels, so its edges don't crawl.

use crate::light::{Lamp, chosen};
use crate::view::{FACES, Matrix, NEAR, View, axes, row, rows};
use crate::{Beam, Light};
use bytemuck::{Pod, Zeroable};
use kepler_math::Vec3;

/// The side of a page of the atlas, in texels. Every graphics card has 2D textures this large.
pub const ATLAS: u32 = 2048;
/// The views of a parallel light, each further from the eye than the last.
pub const CASCADES: usize = 4;
/// The side of the largest tile: what each cascade wants.
pub const LARGEST: u32 = 1024;
/// The side of the smallest tile. With [`MOST_VIEWS`] of them, a page is full.
pub const SMALLEST: u32 = 128;
/// The most views that a [`ShadowBudget`] allows.
pub const MOST_VIEWS: usize = 256;
/// The most pages that a [`ShadowBudget`] allows.
pub const MOST_PAGES: u32 = 8;
/// The widest spot, from its axis to its edge in radians, that casts shadows with one view and
/// takes a cookie. A wider one casts them as a bulb, with a cube.
pub const WIDEST_SPOT: f32 = 1.3;
/// The pictures that [`Renderer::set_cookies`](crate::Renderer::set_cookies) keeps.
pub const COOKIES: usize = 8;
/// The side of a cookie on the graphics card, in texels. Pictures of another size are scaled.
pub const COOKIE_SIZE: u32 = 256;
/// Texels at each side of a tile beyond what its view must show, so that the samples around a
/// point, which soften the edge of a shadow, stay inside the tile.
const BORDER: u32 = 2;
/// Of the depth of each split from the eye: how much it follows the logarithm of the depth,
/// against the depth itself. More gives the near cascades more texels.
const SPLIT: f32 = 0.75;
/// No view, for the shader.
pub(crate) const NONE: u32 = u32::MAX;
/// The bit of [`Lamp::shadow`] that says six views, a cube, follow, not one.
pub(crate) const CUBE: u32 = 1 << 31;

/// What a frame may spend on shadows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShadowBudget {
    /// The most views it draws: a cascade, a face of a cube or a spot each. At most
    /// [`MOST_VIEWS`].
    pub views: usize,
    /// The pages of the atlas, each [`ATLAS`] texels on a side, 16 MiB. From 1 to [`MOST_PAGES`].
    pub pages: u32,
}

impl Default for ShadowBudget {
    /// The sun's cascades fill a page. The other holds four more parallel lights, or about
    /// twenty lamps nearby.
    fn default() -> Self {
        Self {
            views: 40,
            pages: 2,
        }
    }
}

impl ShadowBudget {
    /// Within the limits.
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            views: self.views.min(MOST_VIEWS),
            pages: self.pages.clamp(1, MOST_PAGES),
        }
    }
}

/// A square of the atlas, in texels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub page: u32,
    pub x: u32,
    pub y: u32,
    pub size: u32,
}

/// A view of the shadows for the shader. 96 bytes, as `ShadowView` in `shadow.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct ShadowView {
    /// From the world to the view's picture: x and y from -1 to 1 across the tile, depth from 0
    /// at the light to 1.
    pub from_world: Matrix,
    /// Where the tile lies in its page, from 0 to 1: the corner, then the size.
    pub rect: [f32; 4],
    /// -1 for a view without a tile, which only places a cookie.
    pub page: i32,
    /// The size of a texel in metres: for a perspective view, at one metre ahead of the light.
    pub texel: f32,
    /// Of a cascade: how far from the eye it reaches, in depth. Others have 0.
    pub far: f32,
    /// How much larger the tile is than what the view must show, for [`BORDER`]: a point within
    /// `1 / widen` of the middle is inside.
    pub widen: f32,
}

/// How a light casts its shadows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Cascades {
        to_light: Vec3,
    },
    Cube {
        at: Vec3,
        reach: f32,
    },
    Spot {
        at: Vec3,
        toward: Vec3,
        outer: f32,
        reach: f32,
    },
}

impl Kind {
    fn views(self) -> usize {
        match self {
            Self::Cascades { .. } => CASCADES,
            Self::Cube { .. } => 6,
            Self::Spot { .. } => 1,
        }
    }
}

/// A light that wants shadows: the sun, with no index, or a lamp of the frame.
#[derive(Clone, Copy, Debug)]
struct Wanted {
    lamp: Option<usize>,
    kind: Kind,
    size: u32,
}

/// Which lights of a frame cast shadows, their views and the tiles of the atlas.
#[derive(Clone, Debug)]
pub struct Plan {
    pub(crate) views: Vec<ShadowView>,
    /// The views that the frame draws, by their index in `views`, and their tiles.
    pub(crate) drawn: Vec<(usize, Tile)>,
    /// For each lamp of the frame: its first view, with [`CUBE`] for six, or [`NONE`].
    pub(crate) shadows: Vec<u32>,
    /// For each lamp of the frame: its cookie, or [`NONE`].
    pub(crate) cookies: Vec<u32>,
    /// The first of the sun's cascades, or [`NONE`].
    pub(crate) sun: u32,
    /// The index in the lights given of each lamp of the frame.
    given: Vec<usize>,
}

impl Plan {
    /// The shadows of a frame that `view` sees in a picture `aspect` times wider than high, lit
    /// by the sun and `lights`, as [`Renderer::set_lights`](crate::Renderer::set_lights) takes
    /// them.
    #[must_use]
    pub fn new(view: &View, aspect: f32, lights: &[Light], budget: ShadowBudget) -> Self {
        let (given, first) = chosen(lights, view.eye);
        Self::of(view, aspect, lights, &given, first, budget)
    }

    /// For the lamps that [`chosen`] gives.
    pub(crate) fn of(
        view: &View,
        aspect: f32,
        lights: &[Light],
        given: &[usize],
        first: usize,
        budget: ShadowBudget,
    ) -> Self {
        let budget = budget.clamped();
        let mut wanted = vec![];
        // A sun below the horizon casts none: the ground hides it.
        if let Some(to_sun) = view.to_sun.normalized().filter(|s| s.y > 0.0) {
            wanted.push(Wanted {
                lamp: None,
                kind: Kind::Cascades { to_light: to_sun },
                size: LARGEST,
            });
        }
        let mut lamps = vec![];
        for (k, &i) in given.iter().enumerate() {
            let light = &lights[i];
            if !light.shadows {
                continue;
            }
            let Some(kind) = kind(light) else { continue };
            if k < first {
                wanted.push(Wanted {
                    lamp: Some(k),
                    kind,
                    size: LARGEST,
                });
            } else if seen(view, aspect, light.at, light.reach) {
                let near = light.reach / (light.at - view.eye).length().max(light.reach);
                let most = if kind.views() == 1 {
                    LARGEST
                } else {
                    LARGEST / 2
                };
                lamps.push((near, k, kind, most));
            }
        }
        // The largest first, and at the same size the order given.
        lamps.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (near, k, kind, most) in lamps {
            wanted.push(Wanted {
                lamp: Some(k),
                kind,
                size: size_for(near, most),
            });
        }
        let mut taken: Vec<Wanted> = vec![];
        let mut views = 0;
        for w in wanted {
            if views + w.kind.views() <= budget.views {
                views += w.kind.views();
                taken.push(w);
            }
        }
        let room = u64::from(budget.pages) * u64::from(ATLAS) * u64::from(ATLAS);
        let area = |taken: &[Wanted]| -> u64 {
            taken
                .iter()
                .map(|w| w.kind.views() as u64 * u64::from(w.size) * u64::from(w.size))
                .sum()
        };
        while area(&taken) > room {
            match taken.iter_mut().rev().find(|w| w.size > SMALLEST) {
                Some(w) => w.size /= 2,
                None => {
                    taken.pop();
                }
            }
        }
        // Largest first, so that each tile starts at a multiple of its own size.
        let mut order: Vec<(usize, usize)> = taken
            .iter()
            .enumerate()
            .flat_map(|(t, w)| (0..w.kind.views()).map(move |v| (t, v)))
            .collect();
        order.sort_by_key(|&(t, _)| std::cmp::Reverse(taken[t].size));
        let mut tiles = vec![vec![]; taken.len()];
        let mut offset = 0u64;
        for &(t, _) in &order {
            tiles[t].push(tile(offset, taken[t].size));
            offset += u64::from(taken[t].size) * u64::from(taken[t].size);
        }

        let mut plan = Self {
            views: vec![],
            drawn: vec![],
            shadows: vec![NONE; given.len()],
            cookies: vec![NONE; given.len()],
            sun: NONE,
            given: given.to_vec(),
        };
        for (w, tiles) in taken.iter().zip(tiles) {
            let start = index(plan.views.len());
            for (v, t) in tiles.into_iter().enumerate() {
                plan.drawn.push((plan.views.len(), t));
                plan.views.push(view_of(w.kind, v, Some(t), view, aspect));
            }
            match w.lamp {
                None => plan.sun = start,
                Some(k) => {
                    let cube = if w.kind.views() == 6 { CUBE } else { 0 };
                    plan.shadows[k] = start | cube;
                }
            }
        }
        // A spot's cookie needs its view, with a tile or without.
        for (k, &i) in given.iter().enumerate() {
            let light = &lights[i];
            let Some(cookie) = light.cookie.filter(|&c| usize::from(c) < COOKIES) else {
                continue;
            };
            let Some(kind @ Kind::Spot { .. }) = kind(light) else {
                continue;
            };
            if plan.shadows[k] == NONE {
                plan.shadows[k] = index(plan.views.len());
                plan.views.push(view_of(kind, 0, None, view, aspect));
            }
            plan.cookies[k] = u32::from(cookie);
        }
        plan
    }

    /// Gives each lamp of the frame its views and cookie.
    pub(crate) fn apply(&self, lamps: &mut [Lamp]) {
        for ((lamp, &shadow), &cookie) in lamps.iter_mut().zip(&self.shadows).zip(&self.cookies) {
            lamp.shadow = shadow;
            lamp.cookie = cookie;
        }
    }

    /// The lights that cast shadows this frame, as indices into the lights given, in the order
    /// of the budget.
    #[must_use]
    pub fn casting(&self) -> Vec<usize> {
        let mut casting: Vec<(u32, usize)> = self
            .shadows
            .iter()
            .zip(&self.given)
            .filter(|&(&s, _)| s != NONE && self.views[(s & !CUBE) as usize].page >= 0)
            .map(|(&s, &i)| (s & !CUBE, i))
            .collect();
        casting.sort_unstable();
        casting.into_iter().map(|(_, i)| i).collect()
    }

    /// Whether drawn view `slot`, the index of its tile in [`Plan::tiles`], may see some of the
    /// sphere of `radius` around `middle`. What it doesn't see draws nothing into its tile: its
    /// depth is cut at the near and far planes too.
    pub(crate) fn sees(&self, slot: usize, middle: Vec3, radius: f32) -> bool {
        let m = &self.views[self.drawn[slot].0].from_world;
        let row = |r: usize| [m[0][r], m[1][r], m[2][r], m[3][r]];
        let (x, y, z, w) = (row(0), row(1), row(2), row(3));
        let add = |a: [f32; 4], b: [f32; 4], k: f32| std::array::from_fn(|i| a[i] + k * b[i]);
        // Inside: -w ≤ x ≤ w, -w ≤ y ≤ w and 0 ≤ z ≤ w.
        let planes: [[f32; 4]; 6] = [
            add(w, x, 1.0),
            add(w, x, -1.0),
            add(w, y, 1.0),
            add(w, y, -1.0),
            z,
            add(w, z, -1.0),
        ];
        planes.iter().all(|p| {
            let normal = Vec3::new(p[0], p[1], p[2]);
            let length = normal.length();
            let at = normal.dot(middle) + p[3];
            if length > 0.0 {
                at >= -radius * length
            } else {
                at >= 0.0
            }
        })
    }

    /// For each tile of [`Plan::tiles`], the indices of `things` that its view draws: those that
    /// may cast a shadow into it. The renderer draws no other.
    #[must_use]
    pub fn drawn_into(&self, things: &[crate::Thing]) -> Vec<Vec<usize>> {
        (0..self.drawn.len())
            .map(|slot| {
                (0..things.len())
                    .filter(|&i| {
                        let (middle, radius) = things[i].bounds();
                        self.sees(slot, middle, radius)
                    })
                    .collect()
            })
            .collect()
    }

    /// Whether the sun casts shadows this frame.
    #[must_use]
    pub fn sun_casts(&self) -> bool {
        self.sun != NONE
    }

    /// The tiles that the frame draws, one for each view.
    #[must_use]
    pub fn tiles(&self) -> Vec<Tile> {
        self.drawn.iter().map(|&(_, t)| t).collect()
    }

    /// The tiles of light `i` of those given, in the order of its views: [`CASCADES`], six faces
    /// or one. None if it casts no shadows this frame.
    #[must_use]
    pub fn tiles_of(&self, i: usize) -> Vec<Tile> {
        let Some(k) = self.given.iter().position(|&g| g == i) else {
            return vec![];
        };
        self.tiles_from(self.shadows[k])
    }

    /// The tiles of the sun's cascades.
    #[must_use]
    pub fn sun_tiles(&self) -> Vec<Tile> {
        self.tiles_from(self.sun)
    }

    fn tiles_from(&self, shadow: u32) -> Vec<Tile> {
        if shadow == NONE {
            return vec![];
        }
        let first = (shadow & !CUBE) as usize;
        let count = if shadow & CUBE == 0 { 1 } else { 6 };
        let count = match self.views[first].far {
            far if far > 0.0 => CASCADES,
            _ => count,
        };
        self.drawn
            .iter()
            .filter(|(v, _)| (first..first + count).contains(v))
            .map(|&(_, t)| t)
            .collect()
    }
}

fn index(n: usize) -> u32 {
    u32::try_from(n).expect("fewer views than LIGHTS and MOST_VIEWS")
}

/// How `light` casts shadows, if it can.
fn kind(light: &Light) -> Option<Kind> {
    let (at, reach) = (light.at, light.reach);
    match light.beam {
        Beam::Parallel { toward } => Some(Kind::Cascades {
            to_light: -toward.normalized()?,
        }),
        Beam::Around | Beam::Rectangle { .. } | Beam::Disc { .. } | Beam::Tube { .. } => {
            Some(Kind::Cube { at, reach })
        }
        Beam::Cone { toward, outer, .. } => {
            let toward = toward.normalized().unwrap_or(-Vec3::Y);
            if outer <= WIDEST_SPOT {
                Some(Kind::Spot {
                    at,
                    toward,
                    outer: outer.max(1e-3),
                    reach,
                })
            } else {
                Some(Kind::Cube { at, reach })
            }
        }
    }
}

/// The tile for a lamp that looks `near` large, from 0 to 1: a power of two up to `most`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Between 0 and 2048.
fn size_for(near: f32, most: u32) -> u32 {
    let wanted = (near.clamp(0.0, 1.0) * 2.0 * LARGEST as f32) as u32;
    let size = if wanted == 0 {
        SMALLEST
    } else {
        1 << (31 - wanted.leading_zeros())
    };
    size.clamp(SMALLEST, most)
}

/// Whether the view may see some of a sphere.
pub(crate) fn seen(view: &View, aspect: f32, at: Vec3, reach: f32) -> bool {
    let ((right, up, back), [w, h]) = view.frame(aspect);
    let p = at - view.eye;
    let (x, y, depth) = (p.dot(right), p.dot(up), -p.dot(back));
    let out = |across: f32, half: f32| (across.abs() - half * depth) / half.hypot(1.0) > reach;
    !(depth < NEAR - reach || out(x, w) || out(y, h))
}

/// The tile that starts `offset` texels into the atlas, page after page. Tiles come largest
/// first, so the offset is a multiple of `size` squared, and each lies in Morton order inside
/// the one of the size before.
fn tile(offset: u64, size: u32) -> Tile {
    let page_area = u64::from(ATLAS) * u64::from(ATLAS);
    let page = u32::try_from(offset / page_area).expect("at most MOST_PAGES");
    let k = (offset % page_area) / (u64::from(size) * u64::from(size));
    let (mut x, mut y) = (0, 0);
    for bit in 0..16 {
        x |= u32::try_from((k >> (2 * bit)) & 1).expect("a bit") << bit;
        y |= u32::try_from((k >> (2 * bit + 1)) & 1).expect("a bit") << bit;
    }
    Tile {
        page,
        x: x * size,
        y: y * size,
        size,
    }
}

/// View `v` of a light that casts as `kind`, in `tile`, or without one only to place a cookie.
#[allow(clippy::cast_precision_loss)] // Small numbers.
fn view_of(kind: Kind, v: usize, tile: Option<Tile>, view: &View, aspect: f32) -> ShadowView {
    let size = tile.map_or(1.0, |t| t.size as f32);
    let widen = tile.map_or(1.0, |t| t.size as f32 / (t.size - 2 * BORDER) as f32);
    let (from_world, texel, far) = match kind {
        Kind::Cascades { to_light } => cascade(view, aspect, to_light, v, size),
        Kind::Cube { at, reach } => {
            let [right, up, ahead] = FACES[v];
            (
                perspective(at, right, up, ahead, widen, reach),
                2.0 * widen / size,
                0.0,
            )
        }
        Kind::Spot {
            at,
            toward,
            outer,
            reach,
        } => {
            let (right, up, _) = axes(-toward);
            let wide = outer.tan() * widen;
            (
                perspective(at, right, up, toward, wide, reach),
                2.0 * wide / size,
                0.0,
            )
        }
    };
    let rect = tile.map_or([0.0; 4], |t| {
        let a = ATLAS as f32;
        [
            t.x as f32 / a,
            t.y as f32 / a,
            t.size as f32 / a,
            t.size as f32 / a,
        ]
    });
    ShadowView {
        from_world,
        rect,
        page: tile.map_or(-1, |t| i32::try_from(t.page).expect("a few pages")),
        texel,
        far,
        widen,
    }
}

/// How far from the eye each cascade of `view` reaches, in depth: past the target by
/// [`View::shadows`].
#[allow(clippy::cast_precision_loss)] // Small numbers.
pub(crate) fn splits(view: &View) -> [f32; CASCADES] {
    let reach = ((view.eye - view.target).length() + view.shadows.max(0.0)).max(2.0 * NEAR);
    std::array::from_fn(|i| {
        let share = (i + 1) as f32 / CASCADES as f32;
        let linear = NEAR + (reach - NEAR) * share;
        let log = NEAR * (reach / NEAR).powf(share);
        SPLIT * log + (1.0 - SPLIT) * linear
    })
}

/// The middle and radius of the sphere around the part of `view` from `near` to `far` in depth.
/// It depends only on the depths and the angle of the view, so it keeps its size as the view
/// moves and turns.
pub(crate) fn sphere(view: &View, aspect: f32, near: f32, far: f32) -> (Vec3, f32) {
    let ((_, _, back), [w, h]) = view.frame(aspect);
    // The square of how far a corner is from the middle of the picture, at one metre ahead.
    let k2 = w * w + h * h;
    // Where the near and far corners are as far from it, along the middle of the view.
    let middle = ((far + near) * (1.0 + k2) * 0.5).min(far);
    let radius = ((middle - near).powi(2) + k2 * near * near)
        .max(k2 * far * far + (far - middle).powi(2))
        .sqrt();
    (view.eye - back * middle, radius)
}

/// Cascade `c` of `view` for a light from `to_light`: its matrix, texel and far depth.
fn cascade(view: &View, aspect: f32, to_light: Vec3, c: usize, size: f32) -> (Matrix, f32, f32) {
    let splits = splits(view);
    let near = if c == 0 { NEAR } else { splits[c - 1] };
    let far = splits[c];
    let (middle, radius) = sphere(view, aspect, near, far);
    // The sphere fills the tile but its border, and a texel more on each side, as the middle
    // moves by up to one.
    let texel = 2.0 * radius / (size - 2.0 * (BORDER + 1) as f32);
    let half = texel * size / 2.0;
    let (right, up, back) = axes(to_light);
    // The middle moves in whole texels, so the texels of the map stay where they were.
    let snap = |x: f32| (x / texel).floor() * texel;
    let (x, y) = (snap(middle.dot(right)), snap(middle.dot(up)));
    // Things between the light and the sphere cast shadows into it, so the depth starts farther
    // toward the light: as far as the shadows reach.
    let top = middle.dot(back) + radius + splits[CASCADES - 1];
    let bottom = middle.dot(back) - radius;
    let depth = top - bottom;
    let m = rows([
        row(right, Vec3::ZERO, 1.0 / half, -x / half),
        row(up, Vec3::ZERO, 1.0 / half, -y / half),
        row(back, Vec3::ZERO, -1.0 / depth, top / depth),
        [0.0, 0.0, 0.0, 1.0],
    ]);
    (m, texel, far)
}

/// From the world to a view from `at` along `ahead`, `wide` across from its middle to each side
/// at one metre, from a near plane to `reach`.
fn perspective(at: Vec3, right: Vec3, up: Vec3, ahead: Vec3, wide: f32, reach: f32) -> Matrix {
    let far = reach.max(1e-3);
    let near = far / 200.0;
    let a = far / (far - near);
    rows([
        row(right, at, 1.0 / wide, 0.0),
        row(up, at, 1.0 / wide, 0.0),
        row(ahead, at, a, -a * near),
        row(ahead, at, 1.0, 0.0),
    ])
}

/// The constants of `shadow.wgsl`, then the file.
pub(crate) fn wgsl() -> String {
    format!(
        "const ATLAS: u32 = {ATLAS}u;\nconst CASCADES: u32 = {CASCADES}u;\n\
         const NO_VIEW: u32 = {NONE}u;\nconst CUBE: u32 = {CUBE}u;\n{}",
        include_str!("shadow.wgsl")
    )
}

/// Scales `picture` to a cookie of [`COOKIE_SIZE`] texels on a side, bilinear, in the bytes as
/// they are.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)] // Small pictures.
pub(crate) fn cookie(picture: &crate::Texture) -> Vec<u8> {
    let [w, h] = picture.size;
    let side = COOKIE_SIZE as usize;
    let mut out = vec![255; side * side * 4];
    if w == 0 || h == 0 || picture.rgba.len() < (w * h * 4) as usize {
        return out;
    }
    let texel =
        |x: usize, y: usize, c: usize| f32::from(picture.rgba[(y * w as usize + x) * 4 + c]);
    for y in 0..side {
        for x in 0..side {
            let u = ((x as f32 + 0.5) / side as f32 * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
            let v = ((y as f32 + 0.5) / side as f32 * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
            let (x0, y0) = (u as usize, v as usize);
            let (x1, y1) = ((x0 + 1).min(w as usize - 1), (y0 + 1).min(h as usize - 1));
            let (fu, fv) = (u - x0 as f32, v - y0 as f32);
            for c in 0..4 {
                let top = texel(x0, y0, c) * (1.0 - fu) + texel(x1, y0, c) * fu;
                let bottom = texel(x0, y1, c) * (1.0 - fu) + texel(x1, y1, c) * fu;
                out[(y * side + x) * 4 + c] = (top * (1.0 - fv) + bottom * fv).round() as u8;
            }
        }
    }
    out
}

/// Apart by as much as every graphics card allows for an offset.
pub(crate) const CASTER_STRIDE: u64 = 256;

/// The atlas, the views and the cookies on the graphics card.
pub(crate) struct Atlas {
    pub budget: ShadowBudget,
    /// Every page, for the shader.
    pub pages: wgpu::TextureView,
    /// Each page alone, to draw into.
    pub layers: Vec<wgpu::TextureView>,
    /// [`MOST_VIEWS`] and [`LIGHTS`](crate::LIGHTS) of them: a lamp may have a cookie without
    /// shadows.
    pub views: wgpu::Buffer,
    /// The matrix of each view drawn, [`CASTER_STRIDE`] apart.
    pub casters: wgpu::Buffer,
    pub caster_layout: wgpu::BindGroupLayout,
    pub caster_group: wgpu::BindGroup,
    cookies: wgpu::Texture,
    pub cookie_view: wgpu::TextureView,
}

impl Atlas {
    /// Bytes of its pages.
    pub fn bytes(&self) -> u64 {
        crate::stats::bytes(self.pages.texture())
    }

    pub fn new(gpu: &crate::Gpu, budget: ShadowBudget) -> Self {
        let device = &gpu.device;
        let budget = budget.clamped();
        let (pages, layers) = pages(device, budget.pages);
        let views = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow views"),
            size: ((MOST_VIEWS + crate::LIGHTS) * size_of::<ShadowView>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let casters = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("casters"),
            size: MOST_VIEWS as u64 * CASTER_STRIDE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let matrix = wgpu::BufferSize::new(size_of::<Matrix>() as u64);
        let caster_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("casters"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: matrix,
                },
                count: None,
            }],
        });
        let caster_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("casters"),
            layout: &caster_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &casters,
                    offset: 0,
                    size: matrix,
                }),
            }],
        });
        let cookies = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cookies"),
            size: wgpu::Extent3d {
                width: COOKIE_SIZE,
                height: COOKIE_SIZE,
                depth_or_array_layers: COOKIES as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let cookie_view = cookies.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let atlas = Self {
            budget,
            pages,
            layers,
            views,
            casters,
            caster_layout,
            caster_group,
            cookies,
            cookie_view,
        };
        atlas.set_cookies(gpu, &[]);
        atlas
    }

    /// Makes the pages again if the budget has another number of them. Says whether it did.
    pub fn set_budget(&mut self, gpu: &crate::Gpu, budget: ShadowBudget) -> bool {
        let budget = budget.clamped();
        let again = budget.pages != self.budget.pages;
        if again {
            (self.pages, self.layers) = pages(&gpu.device, budget.pages);
        }
        self.budget = budget;
        again
    }

    /// Sends the views of `plan`, and the matrix of each view it draws.
    pub fn write(&self, gpu: &crate::Gpu, plan: &Plan) {
        if !plan.views.is_empty() {
            gpu.queue
                .write_buffer(&self.views, 0, bytemuck::cast_slice(&plan.views));
        }
        let mut casters = vec![0u8; plan.drawn.len() * CASTER_STRIDE as usize];
        for (slot, &(v, _)) in casters.chunks_mut(CASTER_STRIDE as usize).zip(&plan.drawn) {
            let m = bytemuck::bytes_of(&plan.views[v].from_world);
            slot[..m.len()].copy_from_slice(m);
        }
        if !casters.is_empty() {
            gpu.queue.write_buffer(&self.casters, 0, &casters);
        }
    }

    /// Each of `pictures` as a cookie, the first [`COOKIES`] of them. The others are white.
    pub fn set_cookies(&self, gpu: &crate::Gpu, pictures: &[crate::Texture]) {
        let white = vec![255u8; (COOKIE_SIZE * COOKIE_SIZE * 4) as usize];
        for layer in 0..COOKIES {
            let bytes = pictures.get(layer).map_or_else(|| white.clone(), cookie);
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.cookies,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: u32::try_from(layer).expect("a few"),
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(COOKIE_SIZE * 4),
                    rows_per_image: Some(COOKIE_SIZE),
                },
                wgpu::Extent3d {
                    width: COOKIE_SIZE,
                    height: COOKIE_SIZE,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
}

/// The pages of the atlas: all of them, and each alone.
fn pages(device: &wgpu::Device, count: u32) -> (wgpu::TextureView, Vec<wgpu::TextureView>) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shadow atlas"),
        size: wgpu::Extent3d {
            width: ATLAS,
            height: ATLAS,
            depth_or_array_layers: count,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        // One page is a 2D texture, which a browser would bind as such, not as an array.
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
    });
    let all = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    let layers = (0..count)
        .map(|layer| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        })
        .collect();
    (all, layers)
}

#[cfg(test)]
mod tests;
