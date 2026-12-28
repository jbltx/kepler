//! Places the nodes of a screen with taffy, lays out its texts with glyph_brush, and gives quads
//! for [`kepler_render::Overlay`].

use crate::document::{Align, Direction};
use crate::show::{Shown, ShownContent};
use glyph_brush::ab_glyph::FontArc;
use glyph_brush::{
    BrushAction, BrushError, GlyphBrush, GlyphBrushBuilder, GlyphCruncher, GlyphVertex, Section,
    Text,
};
use kepler_render::Quad;
use taffy::{
    AlignItems, AvailableSpace, Dimension, FlexDirection, JustifyContent, LengthPercentage, NodeId,
    Size, Style, TaffyTree,
};

/// A bar without a size, in pixels of the document.
const BAR: [f32; 2] = [160.0, 10.0];
const FIRST_ATLAS: u32 = 256;
/// Every graphics card can do this.
const MOST_ATLAS: u32 = 2048;

/// What changes in the atlas of glyphs. Give each to the [`kepler_render::Overlay`], in order.
#[derive(Debug, PartialEq, Eq)]
pub enum AtlasChange<'a> {
    /// A new, empty atlas of this size.
    Resize([u32; 2]),
    /// `size[0]` bytes for each of `size[1]` rows.
    Write {
        at: [u32; 2],
        size: [u32; 2],
        pixels: &'a [u8],
    },
}

/// Turns what a screen shows into quads. It keeps the glyphs that it drew before, in the atlas.
pub struct Painter {
    brush: GlyphBrush<Quad>,
    glyphs: Vec<Quad>,
    /// Whether the atlas has the size of the brush yet.
    has_atlas: bool,
}

impl Default for Painter {
    fn default() -> Self {
        Self::new()
    }
}

/// A text to draw: where, and its own part of [`Shown`].
struct Placed<'a> {
    at: [f32; 2],
    width: f32,
    text: &'a str,
    size: f32,
    color: [f32; 4],
}

impl Painter {
    /// # Panics
    /// Never: the font is part of the program.
    #[must_use]
    pub fn new() -> Self {
        let font = FontArc::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT)
            .expect("the font of the program is valid");
        let brush = GlyphBrushBuilder::using_font(font)
            .initial_cache_size((FIRST_ATLAS, FIRST_ATLAS))
            .build();
        Self {
            brush,
            glyphs: vec![],
            has_atlas: false,
        }
    }

    /// The quads of `shown` on a frame of `size` pixels, back to front. `scale` is pixels per
    /// pixel of the document, as a window's scale factor. `atlas` gets what changed in the atlas.
    pub fn paint(
        &mut self,
        shown: Option<&Shown>,
        size: [u32; 2],
        scale: f32,
        mut atlas: impl FnMut(AtlasChange<'_>),
    ) -> Vec<Quad> {
        if !self.has_atlas {
            let (width, height) = self.brush.texture_dimensions();
            atlas(AtlasChange::Resize([width, height]));
            self.has_atlas = true;
        }
        let mut quads = vec![];
        let mut texts = vec![];
        if let Some(shown) = shown {
            self.place(shown, size, scale, &mut quads, &mut texts);
        }
        for text in &texts {
            let [r, g, b, a] = text.color;
            self.brush.queue(
                Section::default()
                    .with_screen_position((text.at[0], text.at[1]))
                    // A bit more, so that rounding never wraps a line.
                    .with_bounds((text.width + 1.0, f32::INFINITY))
                    .add_text(
                        Text::new(text.text)
                            .with_scale(text.size)
                            .with_color([r, g, b, a]),
                    ),
            );
        }
        let action = loop {
            let result = self.brush.process_queued(
                |rect, pixels| {
                    atlas(AtlasChange::Write {
                        at: rect.min,
                        size: [rect.width(), rect.height()],
                        pixels,
                    });
                },
                glyph,
            );
            match result {
                Ok(action) => break Some(action),
                Err(BrushError::TextureTooSmall { suggested }) => {
                    let (width, height) = self.brush.texture_dimensions();
                    let bigger = (suggested.0.min(MOST_ATLAS), suggested.1.min(MOST_ATLAS));
                    // So many glyphs at once don't fit. The frame goes without them. The brush
                    // keeps what it could not draw queued, so a new one with the same atlas size
                    // starts the next frame clean, and the atlas starts over too.
                    if bigger == (width, height) {
                        self.brush = self.brush.to_builder().build();
                        self.has_atlas = false;
                        break None;
                    }
                    self.brush.resize_texture(bigger.0, bigger.1);
                    atlas(AtlasChange::Resize([bigger.0, bigger.1]));
                }
            }
        };
        match action {
            Some(BrushAction::Draw(glyphs)) => self.glyphs = glyphs,
            Some(BrushAction::ReDraw) => {}
            None => self.glyphs.clear(),
        }
        quads.extend_from_slice(&self.glyphs);
        quads
    }

    /// Adds the boxes and bars to `quads`, and the texts to `texts`.
    fn place<'a>(
        &mut self,
        shown: &'a Shown,
        [width, height]: [u32; 2],
        scale: f32,
        quads: &mut Vec<Quad>,
        texts: &mut Vec<Placed<'a>>,
    ) {
        let mut tree: TaffyTree<(&str, f32)> = TaffyTree::new();
        let Ok(root) = add(&mut tree, shown, scale) else {
            return;
        };
        // The root fills the frame.
        let mut style = tree.style(root).cloned().unwrap_or_default();
        #[allow(clippy::cast_precision_loss)] // A frame is never 2^24 pixels wide.
        let frame = [width as f32, height as f32];
        style.size = Size {
            width: Dimension::length(frame[0]),
            height: Dimension::length(frame[1]),
        };
        let available = Size {
            width: AvailableSpace::Definite(frame[0]),
            height: AvailableSpace::Definite(frame[1]),
        };
        let brush = &mut self.brush;
        let laid_out = tree.set_style(root, style).and_then(|()| {
            tree.compute_layout_with_measure(root, available, |inputs, _, text, style| {
                taffy::compute_leaf_layout(
                    inputs,
                    style,
                    |_, _| 0.0,
                    |known, available| measure(brush, text.as_deref(), known, available),
                )
            })
        });
        if laid_out.is_ok() {
            walk(&tree, root, shown, [0.0; 2], quads, texts);
        }
    }

    #[must_use]
    pub fn atlas_size(&self) -> [u32; 2] {
        let (width, height) = self.brush.texture_dimensions();
        [width, height]
    }
}

/// A glyph as a quad.
fn glyph(vertex: GlyphVertex<'_>) -> Quad {
    let (pixel, uv) = (vertex.pixel_coords, vertex.tex_coords);
    Quad {
        rect: [pixel.min.x, pixel.min.y, pixel.max.x, pixel.max.y],
        uv: [uv.min.x, uv.min.y, uv.max.x, uv.max.y],
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // From 0 to 1.
        color: vertex.extra.color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8),
    }
}

/// How large a text is, if it may be as wide as `available`.
fn measure(
    brush: &mut GlyphBrush<Quad>,
    text: Option<&(&str, f32)>,
    known: Size<Option<f32>>,
    available: Size<AvailableSpace>,
) -> Size<f32> {
    if let Size {
        width: Some(width),
        height: Some(height),
    } = known
    {
        return Size { width, height };
    }
    let Some((text, size)) = text else {
        return Size::ZERO;
    };
    let most = known.width.unwrap_or(match available.width {
        AvailableSpace::Definite(width) => width,
        // Each word on a line of its own.
        AvailableSpace::MinContent => 1.0,
        AvailableSpace::MaxContent => f32::INFINITY,
    });
    let section = Section::default()
        .with_bounds((most, f32::INFINITY))
        .add_text(Text::new(text).with_scale(*size));
    let bounds = brush.glyph_bounds(section);
    let (width, height) = bounds.map_or((0.0, 0.0), |b| (b.width().ceil(), b.height().ceil()));
    Size {
        width: known.width.unwrap_or(width),
        height: known.height.unwrap_or(height),
    }
}

fn add<'a>(
    tree: &mut TaffyTree<(&'a str, f32)>,
    shown: &'a Shown,
    scale: f32,
) -> taffy::TaffyResult<NodeId> {
    let px = |value: f32| value * scale;
    let mut style = Style {
        flex_grow: shown.grow,
        padding: taffy::Rect {
            left: LengthPercentage::length(px(shown.padding)),
            right: LengthPercentage::length(px(shown.padding)),
            top: LengthPercentage::length(px(shown.padding)),
            bottom: LengthPercentage::length(px(shown.padding)),
        },
        ..Style::default()
    };
    let (width, height) = match &shown.content {
        ShownContent::Bar { .. } => (
            Some(shown.width.unwrap_or(BAR[0])),
            Some(shown.height.unwrap_or(BAR[1])),
        ),
        _ => (shown.width, shown.height),
    };
    let side = |value: Option<f32>| value.map_or(Dimension::auto(), |v| Dimension::length(px(v)));
    style.size = Size {
        width: side(width),
        height: side(height),
    };
    match &shown.content {
        ShownContent::Boxes {
            direction,
            gap,
            align,
            justify,
            children,
        } => {
            style.flex_direction = match direction {
                Direction::Row => FlexDirection::Row,
                Direction::Column => FlexDirection::Column,
            };
            style.gap = Size {
                width: LengthPercentage::length(px(*gap)),
                height: LengthPercentage::length(px(*gap)),
            };
            style.align_items = match align {
                Align::Start => AlignItems::FLEX_START,
                Align::Center => AlignItems::CENTER,
                Align::End => AlignItems::FLEX_END,
                Align::Stretch => AlignItems::STRETCH,
            };
            style.justify_content = match justify {
                Align::Start => JustifyContent::FLEX_START,
                Align::Center => JustifyContent::CENTER,
                Align::End => JustifyContent::FLEX_END,
                Align::Stretch => JustifyContent::SPACE_BETWEEN,
            };
            let children = children
                .iter()
                .map(|child| add(tree, child, scale))
                .collect::<Result<Vec<_>, _>>()?;
            tree.new_with_children(style, &children)
        }
        ShownContent::Text { text, size, .. } => {
            tree.new_leaf_with_context(style, (text, px(*size)))
        }
        ShownContent::Bar { .. } => tree.new_leaf(style),
    }
}

fn walk<'a>(
    tree: &TaffyTree<(&'a str, f32)>,
    id: NodeId,
    shown: &'a Shown,
    origin: [f32; 2],
    quads: &mut Vec<Quad>,
    texts: &mut Vec<Placed<'a>>,
) {
    let Ok(layout) = tree.layout(id) else { return };
    let [x, y] = [origin[0] + layout.location.x, origin[1] + layout.location.y];
    let (width, height) = (layout.size.width, layout.size.height);
    if let Some(color) = shown.background {
        quads.push(Quad::solid([x, y, x + width, y + height], color.0));
    }
    let pad = layout.padding;
    let inside = [
        x + pad.left,
        y + pad.top,
        x + width - pad.right,
        y + height - pad.bottom,
    ];
    match &shown.content {
        ShownContent::Boxes { children, .. } => {
            let ids = tree.children(id).unwrap_or_default();
            for (child, shown) in ids.into_iter().zip(children) {
                walk(tree, child, shown, [x, y], quads, texts);
            }
        }
        ShownContent::Text { text, size, color } => {
            let size = tree
                .get_node_context(id)
                .map_or(*size, |(_, scaled)| *scaled);
            texts.push(Placed {
                at: [inside[0], inside[1]],
                width: inside[2] - inside[0],
                text,
                size,
                color: color.0.map(|c| f32::from(c) / 255.0),
            });
        }
        ShownContent::Bar { share, color } if *share > 0.0 => {
            let right = inside[0] + (inside[2] - inside[0]) * share;
            quads.push(Quad::solid(
                [inside[0], inside[1], right, inside[3]],
                color.0,
            ));
        }
        ShownContent::Bar { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Names, Screen, Values};

    const NAMES: Names<'static> = Names {
        numbers: &["health"],
        flags: &["won"],
    };

    fn screen(root: &str) -> Screen {
        let text = format!(r#"{{ "kind": "Screen", "name": "Test", "root": {root} }}"#);
        Screen::read("test.json", &text, &NAMES).unwrap()
    }

    fn paint(painter: &mut Painter, screen: &Screen, values: &Values) -> Vec<Quad> {
        painter.paint(screen.show(values).as_ref(), [400, 300], 1.0, |_| {})
    }

    fn glyphs(quads: &[Quad]) -> Vec<&Quad> {
        quads.iter().filter(|q| q.uv != Quad::SOLID).collect()
    }

    /// Left, top, right and bottom of all of them.
    fn bounds(quads: &[&Quad]) -> [f32; 4] {
        quads
            .iter()
            .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, q| {
                [
                    b[0].min(q.rect[0]),
                    b[1].min(q.rect[1]),
                    b[2].max(q.rect[2]),
                    b[3].max(q.rect[3]),
                ]
            })
    }

    #[test]
    fn boxes_bars_and_texts_are_where_taffy_puts_them() {
        let screen = screen(
            r##"{ "padding": 10, "gap": 5, "children": [
                { "bar": "health", "max": 100, "width": 100, "height": 8, "background": "#000000" },
                { "text": "Health {health}", "size": 20, "color": "#ff000080" }
            ] }"##,
        );
        let mut values = Values::default();
        values.set_number("health", 25.0);
        let quads = paint(&mut Painter::new(), &screen, &values);
        assert_eq!(
            quads[0],
            Quad::solid([10.0, 10.0, 110.0, 18.0], [0, 0, 0, 255])
        );
        assert_eq!(quads[1], Quad::solid([10.0, 10.0, 35.0, 18.0], [255; 4]));
        let glyphs = glyphs(&quads);
        // "Health 25" without the space.
        assert_eq!(glyphs.len(), 8);
        assert!(glyphs.iter().all(|g| g.color == [255, 0, 0, 128]));
        let [left, top, right, bottom] = bounds(&glyphs);
        assert!((10.0..13.0).contains(&left), "{left}");
        assert!((23.0..30.0).contains(&top), "below the bar: {top}");
        assert!((60.0..120.0).contains(&right), "{right}");
        assert!(bottom < 23.0 + 20.0, "{bottom}");
    }

    #[test]
    fn the_root_fills_the_frame_so_a_text_can_be_in_the_middle() {
        let screen = screen(
            r#"{ "align": "center", "justify": "center", "children": [
                { "text": "Victory!", "size": 48, "when": "won" }
            ] }"#,
        );
        let mut painter = Painter::new();
        let mut values = Values::default();
        assert!(paint(&mut painter, &screen, &values).is_empty());
        values.set_flag("won", true);
        let quads = paint(&mut painter, &screen, &values);
        let [left, top, right, bottom] = bounds(&glyphs(&quads));
        let middle = [(left + right) / 2.0, (top + bottom) / 2.0];
        assert!((middle[0] - 200.0).abs() < 6.0, "{middle:?}");
        assert!((middle[1] - 150.0).abs() < 12.0, "{middle:?}");
        // Twice as large on a screen with twice the pixels.
        let shown = screen.show(&values);
        let large = painter.paint(shown.as_ref(), [800, 600], 2.0, |_| {});
        let [l, t, r, b] = bounds(&glyphs(&large));
        assert!(((r - l) / (right - left) - 2.0).abs() < 0.1);
        assert!(((b - t) / (bottom - top) - 2.0).abs() < 0.1);
    }

    #[test]
    fn a_row_with_a_part_that_grows() {
        let screen = screen(
            r##"{ "children": [ { "direction": "row", "width": 300, "children": [
                { "bar": "health", "max": 1, "width": 50, "color": "#ff0000" },
                { "bar": "health", "max": 1, "width": 50, "grow": 1, "color": "#00ff00" }
            ] } ] }"##,
        );
        let mut values = Values::default();
        values.set_number("health", 1.0);
        let quads = paint(&mut Painter::new(), &screen, &values);
        assert_eq!(quads[0].rect, [0.0, 0.0, 50.0, 10.0]);
        assert_eq!(quads[1].rect, [50.0, 0.0, 300.0, 10.0]);
    }

    #[test]
    fn the_atlas_hears_of_its_size_and_of_each_glyph_once() {
        let screen = screen(r#"{ "text": "Health {health}" }"#);
        let mut painter = Painter::new();
        let mut values = Values::default();
        values.set_number("health", 7.0);
        let mut changes = vec![];
        let first = |painter: &mut Painter, values: &Values| {
            let mut seen = vec![];
            let quads = painter.paint(screen.show(values).as_ref(), [400, 300], 1.0, |change| {
                seen.push(match change {
                    AtlasChange::Resize(size) => format!("resize {size:?}"),
                    AtlasChange::Write { size, pixels, .. } => {
                        assert_eq!(pixels.len() as u32, size[0] * size[1]);
                        "write".into()
                    }
                });
            });
            (quads, seen)
        };
        let (quads, seen) = first(&mut painter, &values);
        changes.extend(seen);
        assert_eq!(changes[0], "resize [256, 256]");
        assert!(
            changes[1..].iter().all(|c| c == "write") && changes.len() > 1,
            "{changes:?}"
        );
        let (again, seen) = first(&mut painter, &values);
        assert_eq!((again, seen), (quads.clone(), vec![]), "nothing changed");
        values.set_number("health", 77.0);
        let (other, seen) = first(&mut painter, &values);
        assert!(seen.is_empty(), "7 is in the atlas already: {seen:?}");
        assert_eq!(glyphs(&other).len(), glyphs(&quads).len() + 1);
    }

    #[test]
    fn the_atlas_grows_for_many_glyphs_and_has_a_limit() {
        let mut painter = Painter::new();
        let letters: String = ('!'..='~').collect();
        let text = Shown::text(&letters, 120.0, crate::WHITE);
        let mut sizes = vec![];
        let quads = painter.paint(Some(&text), [4000, 4000], 1.0, |change| {
            if let AtlasChange::Resize(size) = change {
                sizes.push(size);
            }
        });
        assert!(sizes.len() > 1, "{sizes:?}");
        assert_eq!(painter.atlas_size(), *sizes.last().unwrap());
        assert!(!glyphs(&quads).is_empty());
        // Far too many for the largest atlas.
        let huge = Shown::text(&letters, 2000.0, crate::WHITE);
        let quads = painter.paint(Some(&huge), [4000, 4000], 4.0, |_| {});
        assert!(painter.atlas_size()[0] <= MOST_ATLAS);
        assert!(glyphs(&quads).is_empty());
        // A normal label still draws after that frame, and again on the next.
        let small = Shown::text("Score", 16.0, crate::WHITE);
        for _ in 0..2 {
            let mut resized = vec![];
            let quads = painter.paint(Some(&small), [800, 600], 1.0, |change| {
                if let AtlasChange::Resize(size) = change {
                    resized.push(size);
                }
            });
            assert_eq!(glyphs(&quads).len(), 5);
            assert!(resized.iter().all(|size| *size == painter.atlas_size()));
        }
    }
}
