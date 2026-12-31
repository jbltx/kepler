//! Places the nodes of a screen with taffy, lays out its texts with glyph_brush, and gives quads
//! for [`kepler_render::Overlay`].

use crate::document::{Align, Direction};
use crate::show::{Shown, ShownContent};
use crate::tags::{self, Placed as PlacedTag, Tag};
use glyph_brush::ab_glyph::FontArc;
use glyph_brush::{
    BrushAction, BrushError, GlyphBrush, GlyphBrushBuilder, GlyphCruncher, GlyphVertex, Section,
    Text,
};
use kepler_render::{Quad, Thing, View};
use taffy::{
    AlignItems, AvailableSpace, Dimension, FlexDirection, JustifyContent, LengthPercentage, NodeId,
    Size, Style, TaffyTree,
};

/// A bar without a size, in pixels of the document.
const BAR: [f32; 2] = [160.0, 10.0];
const FIRST_ATLAS: u32 = 256;
/// Every graphics card can do this.
const MOST_ATLAS: u32 = 2048;
/// Ubuntu Light with only the characters of typed English, made by `fonts/subset.py`. The whole
/// font would add 170 KB to the gzipped web page.
const FONT: &[u8] = include_bytes!("../fonts/ubuntu-light-kepler.ttf");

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

/// A quad, and the layer that it is drawn in: lower layers first.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Layered {
    layer: f32,
    quad: Quad,
}

/// Turns what a screen shows into quads. It keeps the glyphs that it drew before, in the atlas.
pub struct Painter {
    brush: GlyphBrush<Layered>,
    glyphs: Vec<Layered>,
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
    layer: f32,
}

impl Painter {
    /// # Panics
    /// Never: the font is part of the program.
    #[must_use]
    pub fn new() -> Self {
        let font = FontArc::try_from_slice(FONT).expect("the font of the program is valid");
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
        atlas: impl FnMut(AtlasChange<'_>),
    ) -> Vec<Quad> {
        let mut quads = vec![];
        let mut texts = vec![];
        if let Some(shown) = shown {
            self.place(shown, size, scale, &mut quads, &mut texts);
        }
        let boxes = quads.into_iter().map(|quad| Layered { layer: 0.0, quad });
        self.draw(boxes.collect(), &texts, atlas)
    }

    /// Where each tag goes on a frame of `size` pixels, as `view` sees it, or `None` if it isn't
    /// drawn. `occluders` can hide a tag, see [`Occlusion`](crate::Occlusion). `scale` is as for
    /// [`paint`](Self::paint).
    pub fn place_tags(
        &mut self,
        tags: &[Tag],
        view: &View,
        occluders: &[Thing],
        size: [u32; 2],
        scale: f32,
    ) -> Vec<Option<PlacedTag>> {
        tags.iter()
            .map(|tag| {
                let laid_out = self.lay_out_tag(tag, scale)?;
                let layout = laid_out.0.layout(laid_out.1).ok()?;
                let tag_size = [layout.size.width, layout.size.height];
                tags::place(tag, tag_size, view, occluders, size, scale)
            })
            .collect()
    }

    /// The quads of the tags on a frame of `size` pixels, back to front: the farthest tag first,
    /// each with its texts. As for [`place_tags`](Self::place_tags) and [`paint`](Self::paint).
    pub fn paint_tags(
        &mut self,
        tags: &[Tag],
        view: &View,
        occluders: &[Thing],
        size: [u32; 2],
        scale: f32,
        atlas: impl FnMut(AtlasChange<'_>),
    ) -> Vec<Quad> {
        let placed = self.place_tags(tags, view, occluders, size, scale);
        let mut order: Vec<(&Tag, PlacedTag)> = tags
            .iter()
            .zip(placed)
            .filter_map(|(tag, placed)| Some((tag, placed?)))
            .collect();
        // Far to near, so that a nearer bubble covers a farther one. Equal ones keep their order.
        order.sort_by(|a, b| b.1.depth.total_cmp(&a.1.depth));
        let mut boxes = vec![];
        let mut texts = vec![];
        for (layer, (tag, placed)) in order.iter().enumerate() {
            let Some((tree, root)) = self.lay_out_tag(tag, scale) else {
                continue;
            };
            let (mut quads, first_text) = (vec![], texts.len());
            let origin = [placed.rect[0], placed.rect[1]];
            walk(&tree, root, &tag.shown, origin, &mut quads, &mut texts);
            // Past 2^24 tags, neighbours share a layer. A u16 would wrap or panic at 2^16.
            #[allow(clippy::cast_precision_loss)]
            let layer = layer as f32;
            let fade = |alpha: u8| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 255.
                let faded = (f32::from(alpha) * placed.opacity).round() as u8;
                faded
            };
            boxes.extend(quads.into_iter().map(|mut quad| {
                quad.color[3] = fade(quad.color[3]);
                Layered { layer, quad }
            }));
            for text in &mut texts[first_text..] {
                text.layer = layer;
                text.color[3] *= placed.opacity;
            }
        }
        self.draw(boxes, &texts, atlas)
    }

    /// Lays out a tag as large as it is, but no wider than its `wrap`.
    fn lay_out_tag<'a>(
        &mut self,
        tag: &'a Tag,
        scale: f32,
    ) -> Option<(TaffyTree<(&'a str, f32)>, NodeId)> {
        let as_large = Size {
            width: AvailableSpace::MaxContent,
            height: AvailableSpace::MaxContent,
        };
        let (tree, root) = lay_out(&mut self.brush, &tag.shown, scale, None, as_large)?;
        let most = tag.wrap * scale;
        if tree.layout(root).ok()?.size.width <= most {
            return Some((tree, root));
        }
        let narrow = Size {
            width: AvailableSpace::Definite(most),
            height: AvailableSpace::MaxContent,
        };
        lay_out(&mut self.brush, &tag.shown, scale, None, narrow)
    }

    /// Turns boxes and texts into quads, lower layers first, and in each layer the boxes before the
    /// glyphs.
    fn draw(
        &mut self,
        boxes: Vec<Layered>,
        texts: &[Placed<'_>],
        mut atlas: impl FnMut(AtlasChange<'_>),
    ) -> Vec<Quad> {
        if !self.has_atlas {
            let (width, height) = self.brush.texture_dimensions();
            atlas(AtlasChange::Resize([width, height]));
            self.has_atlas = true;
        }
        for text in texts {
            let [r, g, b, a] = text.color;
            self.brush.queue(
                Section::default()
                    .with_screen_position((text.at[0], text.at[1]))
                    // A bit more, so that rounding never wraps a line.
                    .with_bounds((text.width + 1.0, f32::INFINITY))
                    .add_text(
                        Text::new(text.text)
                            .with_scale(text.size)
                            .with_color([r, g, b, a])
                            .with_z(text.layer),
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
        let boxes = boxes.into_iter().map(|b| (b, false));
        let mut all: Vec<(Layered, bool)> = boxes
            .chain(self.glyphs.iter().map(|g| (*g, true)))
            .collect();
        // Stable, so each keeps its order in its layer.
        all.sort_by(|a, b| a.0.layer.total_cmp(&b.0.layer).then(a.1.cmp(&b.1)));
        all.into_iter().map(|(layered, _)| layered.quad).collect()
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
        // The root fills the frame.
        #[allow(clippy::cast_precision_loss)] // A frame is never 2^24 pixels wide.
        let frame = [width as f32, height as f32];
        let available = Size {
            width: AvailableSpace::Definite(frame[0]),
            height: AvailableSpace::Definite(frame[1]),
        };
        if let Some((tree, root)) = lay_out(&mut self.brush, shown, scale, Some(frame), available) {
            walk(&tree, root, shown, [0.0; 2], quads, texts);
        }
    }

    /// Each text of `shown` on a frame of `size` pixels, with the left, top, right and bottom of
    /// its box, in the order of the document. As for [`paint`](Self::paint), and it draws
    /// nothing: a game asks it which text a click is on.
    pub fn texts(&mut self, shown: &Shown, size: [u32; 2], scale: f32) -> Vec<(String, [f32; 4])> {
        let found = self.found_texts(shown, size, scale);
        found
            .into_iter()
            .map(|(text, rect, _)| (text, rect))
            .collect()
    }

    /// As [`texts`](Self::texts), but with the box that holds each text, such as a row with a
    /// label and a mark: a click anywhere on the row is for its label.
    pub fn texts_in_boxes(
        &mut self,
        shown: &Shown,
        size: [u32; 2],
        scale: f32,
    ) -> Vec<(String, [f32; 4])> {
        let found = self.found_texts(shown, size, scale);
        found
            .into_iter()
            .map(|(text, _, around)| (text, around))
            .collect()
    }

    /// Each text, with its box and the one that holds it.
    fn found_texts(
        &mut self,
        shown: &Shown,
        size: [u32; 2],
        scale: f32,
    ) -> Vec<(String, [f32; 4], [f32; 4])> {
        #[allow(clippy::cast_precision_loss)] // A frame is never 2^24 pixels wide.
        let frame = [size[0] as f32, size[1] as f32];
        let available = Size {
            width: AvailableSpace::Definite(frame[0]),
            height: AvailableSpace::Definite(frame[1]),
        };
        let mut found = vec![];
        if let Some((tree, root)) = lay_out(&mut self.brush, shown, scale, Some(frame), available) {
            boxes_of_texts(&tree, root, shown, [0.0; 2], &mut found);
        }
        found
    }

    #[must_use]
    pub fn atlas_size(&self) -> [u32; 2] {
        let (width, height) = self.brush.texture_dimensions();
        [width, height]
    }
}

/// Lays out `shown` with taffy. `root` is the size of the root, if it has one.
fn lay_out<'a>(
    brush: &mut GlyphBrush<Layered>,
    shown: &'a Shown,
    scale: f32,
    root_size: Option<[f32; 2]>,
    available: Size<AvailableSpace>,
) -> Option<(TaffyTree<(&'a str, f32)>, NodeId)> {
    let mut tree: TaffyTree<(&str, f32)> = TaffyTree::new();
    let root = add(&mut tree, shown, scale).ok()?;
    if let Some([width, height]) = root_size {
        let mut style = tree.style(root).cloned().unwrap_or_default();
        style.size = Size {
            width: Dimension::length(width),
            height: Dimension::length(height),
        };
        tree.set_style(root, style).ok()?;
    }
    tree.compute_layout_with_measure(root, available, |inputs, _, text, style| {
        taffy::compute_leaf_layout(
            inputs,
            style,
            |_, _| 0.0,
            |known, available| measure(brush, text.as_deref(), known, available),
        )
    })
    .ok()?;
    Some((tree, root))
}

/// A glyph as a quad, in the layer of its text.
fn glyph(vertex: GlyphVertex<'_>) -> Layered {
    let (pixel, uv) = (vertex.pixel_coords, vertex.tex_coords);
    let quad = Quad {
        rect: [pixel.min.x, pixel.min.y, pixel.max.x, pixel.max.y],
        uv: [uv.min.x, uv.min.y, uv.max.x, uv.max.y],
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // From 0 to 1.
        color: vertex.extra.color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8),
    };
    Layered {
        layer: vertex.extra.z,
        quad,
    }
}

/// How large a text is, if it may be as wide as `available`.
fn measure(
    brush: &mut GlyphBrush<Layered>,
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
                layer: 0.0,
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

/// Adds each text under `id` to `found`, with its own box and the one of the boxes that holds it,
/// as [`Painter::texts`] and [`Painter::texts_in_boxes`] give them. `around` is the box of `id`'s
/// parent; the root holds itself.
fn boxes_of_texts(
    tree: &TaffyTree<(&str, f32)>,
    id: NodeId,
    shown: &Shown,
    origin: [f32; 2],
    found: &mut Vec<(String, [f32; 4], [f32; 4])>,
) {
    boxes_of_texts_in(tree, id, shown, origin, None, found);
}

fn boxes_of_texts_in(
    tree: &TaffyTree<(&str, f32)>,
    id: NodeId,
    shown: &Shown,
    origin: [f32; 2],
    around: Option<[f32; 4]>,
    found: &mut Vec<(String, [f32; 4], [f32; 4])>,
) {
    let Ok(layout) = tree.layout(id) else { return };
    let [x, y] = [origin[0] + layout.location.x, origin[1] + layout.location.y];
    let rect = [x, y, x + layout.size.width, y + layout.size.height];
    match &shown.content {
        ShownContent::Boxes { children, .. } => {
            let ids = tree.children(id).unwrap_or_default();
            for (child, shown) in ids.into_iter().zip(children) {
                boxes_of_texts_in(tree, child, shown, [x, y], Some(rect), found);
            }
        }
        ShownContent::Text { text, .. } => {
            found.push((text.clone(), rect, around.unwrap_or(rect)));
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

    /// A click finds its text: each box is where the glyphs of its text are drawn, also on a
    /// screen with twice the pixels.
    #[test]
    fn each_text_has_the_box_where_it_is_drawn() {
        let menu = screen(
            r#"{ "align": "center", "justify": "center", "children": [ { "padding": 10, "gap": 4,
                "children": [
                    { "bar": "health", "max": 1, "width": 50 },
                    { "text": "Low", "size": 20, "padding": 2 },
                    { "text": "Victory!", "size": 20, "when": "won" },
                    { "text": "High", "size": 20 }
                ] } ] }"#,
        );
        let values = Values::default();
        let shown = menu.show(&values).unwrap();
        for scale in [1.0, 2.0] {
            let size = [400, 300].map(|side| (side as f32 * scale) as u32);
            let mut painter = Painter::new();
            let texts = painter.texts(&shown, size, scale);
            let words: Vec<&str> = texts.iter().map(|(text, _)| text.as_str()).collect();
            assert_eq!(words, ["Low", "High"]);
            let (low, high) = (texts[0].1, texts[1].1);
            assert!(low[3] <= high[1], "Low above High: {low:?} {high:?}");
            // Each glyph of the screen is in the box of its own text.
            let quads = painter.paint(Some(&shown), size, scale, |_| {});
            let inside = |rect: [f32; 4]| {
                glyphs(&quads)
                    .iter()
                    .filter(|g| {
                        g.rect[0] >= rect[0]
                            && g.rect[1] >= rect[1]
                            && g.rect[2] <= rect[2]
                            && g.rect[3] <= rect[3]
                    })
                    .count()
            };
            assert_eq!(inside(low), 3, "{low:?}");
            assert_eq!(inside(high), 4, "{high:?}");
            assert_eq!(glyphs(&quads).len(), 7);
        }
        // The box that holds a text: the whole row, also beside the text.
        let row = screen(
            r#"{ "children": [ { "direction": "row", "padding": 6, "width": 200,
                "children": [ { "text": "Low", "size": 20 } ] } ] }"#,
        );
        let shown = row.show(&values).unwrap();
        let mut painter = Painter::new();
        let text = painter.texts(&shown, [400, 300], 1.0)[0].1;
        let held = painter.texts_in_boxes(&shown, [400, 300], 1.0);
        assert_eq!(held.len(), 1);
        let (word, around) = (&held[0].0, held[0].1);
        assert_eq!(word, "Low");
        assert!((around[2] - around[0] - 200.0).abs() < 0.5, "{around:?}");
        assert!(around[0] < text[0] && around[1] < text[1] && around[2] > text[2] + 100.0);
        // Nothing shown, nothing found.
        let empty = screen(r#"{ "children": [] }"#).show(&values).unwrap();
        assert!(Painter::new().texts(&empty, [400, 300], 1.0).is_empty());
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

    mod tags {
        use super::*;
        use crate::{Color, Edges, Occlusion, Tag, WHITE};
        use kepler_math::Vec3;

        const FRAME: [u32; 2] = [800, 600];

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

        fn bubble(at: Vec3, words: &str, background: [u8; 4]) -> Tag {
            let mut shown = Shown::text(words, 18.0, Color([0, 0, 0, 255]));
            shown.padding = 6.0;
            shown.background = Some(Color(background));
            Tag {
                at,
                lift: 4.0,
                wrap: 160.0,
                shown,
                edges: Edges::Clamp { margin: 8.0 },
                occlusion: Occlusion::Ignore,
            }
        }

        fn paint(painter: &mut Painter, tags: &[Tag]) -> Vec<Quad> {
            painter.paint_tags(tags, &view(), &[], FRAME, 1.0, |_| {})
        }

        #[test]
        fn a_bubble_is_drawn_on_its_place_with_its_words_inside() {
            let mut painter = Painter::new();
            let tag = bubble(Vec3::new(1.0, 2.0, 0.0), "Grr", [255; 4]);
            let placed = painter.place_tags(std::slice::from_ref(&tag), &view(), &[], FRAME, 1.0);
            let placed = placed[0].unwrap();
            let quads = paint(&mut painter, &[tag]);
            assert_eq!(quads[0], Quad::solid(placed.rect, [255; 4]));
            let glyphs = glyphs(&quads);
            assert_eq!(glyphs.len(), 3);
            let [left, top, right, bottom] = bounds(&glyphs);
            let r = placed.rect;
            assert!(
                left >= r[0] + 6.0 && right <= r[2] - 6.0,
                "{r:?} {left} {right}"
            );
            assert!(
                top >= r[1] + 6.0 && bottom <= r[3] - 6.0 + 1.0,
                "{r:?} {top} {bottom}"
            );
            let middle = (left + right) / 2.0;
            assert!(
                (middle - placed.anchor[0]).abs() < 2.0,
                "{middle} {placed:?}"
            );
            assert!((r[3] - (placed.anchor[1] - 4.0)).abs() < 1e-3);
        }

        #[test]
        fn words_are_text_and_never_values_or_markup() {
            let words = "<b>{health}</b> & [i]x[/i]";
            let quads = paint(&mut Painter::new(), &[bubble(Vec3::ZERO, words, [255; 4])]);
            let letters = words.chars().filter(|c| !c.is_whitespace()).count();
            assert_eq!(glyphs(&quads).len(), letters);
        }

        #[test]
        fn long_words_wrap_to_the_width_of_the_bubble() {
            let mut painter = Painter::new();
            let short = bubble(Vec3::ZERO, "Hey", [255; 4]);
            let long = bubble(Vec3::ZERO, &"Who goes there? ".repeat(6), [255; 4]);
            let placed = painter.place_tags(&[short, long], &view(), &[], FRAME, 1.0);
            let [short, long] = [placed[0].unwrap().rect, placed[1].unwrap().rect];
            assert!(
                short[2] - short[0] < 60.0,
                "as narrow as its words: {short:?}"
            );
            assert!(long[2] - long[0] <= 160.0 + 1e-3, "{long:?}");
            assert!(
                long[3] - long[1] > 3.0 * (short[3] - short[1]),
                "lines: {long:?}"
            );
            // Twice the pixels, twice as wide.
            let again = bubble(Vec3::ZERO, &"Who goes there? ".repeat(6), [255; 4]);
            let large = painter.place_tags(&[again], &view(), &[], FRAME, 2.0)[0].unwrap();
            assert!(large.rect[2] - large.rect[0] > 160.0 * 1.5, "{large:?}");
        }

        #[test]
        fn a_nearer_bubble_covers_a_farther_one_with_its_words() {
            let near = bubble(Vec3::new(0.0, 1.0, 3.0), "near", [255, 0, 0, 255]);
            let far = bubble(Vec3::new(0.0, 1.0, -3.0), "far", [0, 255, 0, 255]);
            // In either order.
            for tags in [[near.clone(), far.clone()], [far, near]] {
                let quads = paint(&mut Painter::new(), &tags);
                let position = |color: [u8; 4]| quads.iter().position(|q| q.color == color);
                let (red, green) = (position([255, 0, 0, 255]), position([0, 255, 0, 255]));
                let (red, green) = (red.unwrap(), green.unwrap());
                assert!(green < red);
                // The far one's 3 glyphs come between the two backgrounds, the near one's 4 after.
                assert_eq!(red - green, 4, "{quads:?}");
                assert_eq!(quads.len() - red, 5);
            }
        }

        #[test]
        fn a_faded_tag_has_less_alpha_and_a_hidden_one_none() {
            let wall = Thing {
                shape: kepler_render::Shape::Sphere { radius: 1.0 },
                at: kepler_math::Transform {
                    position: Vec3::new(0.0, 3.0, 5.0),
                    ..Default::default()
                },
                color: [0; 3],
                squares: false,
                material: kepler_render::Material::PLAIN,
                glow: 0.0,
            };
            let mut tag = bubble(Vec3::ZERO, "Grr", [255, 255, 255, 200]);
            tag.occlusion = Occlusion::Fade(0.5);
            let mut painter = Painter::new();
            let faded = painter.paint_tags(
                std::slice::from_ref(&tag),
                &view(),
                &[wall],
                FRAME,
                1.0,
                |_| {},
            );
            assert_eq!(faded[0].color, [255, 255, 255, 100]);
            assert!(glyphs(&faded).iter().all(|g| g.color[3] <= 128));
            tag.occlusion = Occlusion::Hide;
            let hidden = painter.paint_tags(&[tag], &view(), &[wall], FRAME, 1.0, |_| {});
            assert!(hidden.is_empty());
        }

        #[test]
        fn a_tag_can_be_a_health_bar() {
            let bar = Shown {
                width: Some(60.0),
                height: Some(6.0),
                grow: 0.0,
                padding: 0.0,
                background: Some(Color([0, 0, 0, 255])),
                content: ShownContent::Bar {
                    share: 0.25,
                    color: WHITE,
                },
            };
            let tag = Tag {
                shown: bar,
                ..bubble(Vec3::ZERO, "", [0; 4])
            };
            let quads = paint(&mut Painter::new(), &[tag]);
            assert_eq!(quads.len(), 2);
            let [back, full] = [quads[0].rect, quads[1].rect];
            assert!((back[2] - back[0] - 60.0).abs() < 1e-3);
            assert!((full[2] - full[0] - 15.0).abs() < 1e-3);
            assert_eq!(full[0], back[0]);
        }

        #[test]
        fn more_tags_than_a_u16_counts_are_drawn_in_order() {
            let square = |color| Tag {
                shown: Shown {
                    width: Some(2.0),
                    height: Some(2.0),
                    grow: 0.0,
                    padding: 0.0,
                    background: Some(Color(color)),
                    content: ShownContent::Bar {
                        share: 1.0,
                        color: Color(color),
                    },
                },
                ..bubble(Vec3::ZERO, "", [0; 4])
            };
            let mut tags = vec![square([0, 0, 0, 255]); usize::from(u16::MAX) + 1];
            tags.push(square([255; 4]));
            let quads = paint(&mut Painter::new(), &tags);
            // A background and a bar each.
            assert_eq!(quads.len(), 2 * tags.len());
            assert_eq!(quads.last().unwrap().color, [255; 4]);
        }
    }

    /// A glyph of the font, or `None` for one it lacks.
    fn glyph(c: char) -> Option<glyph_brush::ab_glyph::GlyphId> {
        use glyph_brush::ab_glyph::Font;
        let font = FontArc::try_from_slice(FONT).unwrap();
        Some(font.glyph_id(c)).filter(|id| id.0 != 0)
    }

    /// The texts of a screen document, at any depth.
    fn texts(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                if let Some(serde_json::Value::String(text)) = map.get("text") {
                    out.push(text.clone());
                }
                map.values().for_each(|v| texts(v, out));
            }
            serde_json::Value::Array(list) => list.iter().for_each(|v| texts(v, out)),
            _ => {}
        }
    }

    #[test]
    fn the_font_is_small_for_the_web_page() {
        // The whole Ubuntu Light is 354 KB.
        assert!(FONT.len() < 32 * 1024, "{} bytes", FONT.len());
    }

    #[test]
    fn the_font_has_typed_english() {
        // As `CHARACTERS` in `fonts/subset.py`.
        let punctuation = "\u{a0}\u{b0}\u{b7}\u{d7}\u{2013}\u{2014}\u{2018}\u{2019}\u{201c}\u{201d}\u{2022}\u{2026}";
        let missing: String = (' '..='~')
            .chain(punctuation.chars())
            .filter(|&c| glyph(c).is_none())
            .collect();
        assert_eq!(missing, "");
        // And no more: a character outside the list falls back to the empty box.
        assert_eq!(glyph('\u{e9}'), None);
    }

    #[test]
    fn the_font_has_every_character_of_the_screens_of_the_games() {
        let games = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../games");
        let mut screens = 0;
        for game in std::fs::read_dir(games).unwrap() {
            let Ok(files) = std::fs::read_dir(game.unwrap().path().join("ui")) else {
                continue;
            };
            for file in files {
                let path = file.unwrap().path();
                let document = serde_json::from_str(&std::fs::read_to_string(&path).unwrap());
                let mut all = vec![];
                texts(&document.unwrap(), &mut all);
                let missing: String = all
                    .concat()
                    .chars()
                    .filter(|&c| glyph(c).is_none())
                    .collect();
                assert_eq!(missing, "", "{}", path.display());
                screens += 1;
            }
        }
        assert!(screens >= 3, "{screens} screens");
    }
}
