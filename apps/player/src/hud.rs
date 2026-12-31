//! The screens of a game, such as arena's `ui/hud.json`, over the picture. They read values that
//! the show takes from the state, and change nothing.

use kepler_arena::{SCREEN_FLAGS, SCREEN_NUMBERS};
use kepler_render::{Batch, Frame, Gpu, Overlay, Quad, Thing, View};
use kepler_ui::{
    Align, AtlasChange, Color, Direction, Names, Painter, Screen, Shown, ShownContent, Tag, Values,
};
use wgpu::TextureFormat;

/// What arena's screens can show. [`ArenaShow`](crate::arena::ArenaShow) fills them in.
pub const NAMES: Names<'static> = Names {
    numbers: &SCREEN_NUMBERS,
    flags: &SCREEN_FLAGS,
};

/// The flag of the menu of keys. Only the window knows whether it is open.
pub const KEYS: &str = "keys";

/// Reads screens, each with its name.
///
/// # Errors
/// All that is wrong with them.
pub fn read(texts: &[(&str, &str)], folder: &str) -> Result<Vec<Screen>, String> {
    let mut screens = vec![];
    let mut problems = vec![];
    for (name, text) in texts {
        match Screen::read(&format!("{folder}{name}"), text, &NAMES) {
            Ok(screen) => screens.push(screen),
            Err(found) => problems.extend(found.iter().map(ToString::to_string)),
        }
    }
    if problems.is_empty() {
        Ok(screens)
    } else {
        Err(format!(
            "the screens can't be shown:\n{}",
            problems.join("\n")
        ))
    }
}

/// What the camera sees of the world, for the tags in it.
pub struct World<'a> {
    pub tags: &'a [Tag],
    pub view: &'a View,
    /// What can hide a tag.
    pub occluders: &'a [Thing],
}

/// Draws tags in the world and screens over a frame.
pub struct Hud {
    screens: Vec<Screen>,
    painters: Vec<Painter>,
    overlays: Vec<Overlay>,
    /// For the tags, under the screens.
    tags: (Painter, Overlay),
    /// Whether the menu of keys is open.
    pub keys: bool,
    /// The player's own line, such as the tick, state hash and frame time. Empty shows nothing.
    pub status: String,
    /// For the status, over the screens.
    status_layer: (Painter, Overlay),
    /// Whether a crosshair shows where the player looks, in the middle of the frame.
    pub crosshair: bool,
    /// For the crosshair, under the screens, so that a menu hides it.
    crosshair_layer: Overlay,
    /// How many times it submitted: once a frame at most, for all its layers.
    submits: u32,
}

/// Half the length of a bar of the crosshair, and half its width, in points.
const CROSSHAIR: [f32; 2] = [7.0, 1.0];
/// A dark edge around it, in points, so that it shows on the sky and on the lava.
const CROSSHAIR_EDGE: f32 = 1.0;

/// The crosshair in the middle of a frame of this many pixels: two bars over a dark edge.
fn crosshair(size: [u32; 2], scale: f32) -> Vec<Quad> {
    let middle = [size[0] as f32 * 0.5, size[1] as f32 * 0.5];
    let [long, wide] = CROSSHAIR.map(|points| points * scale);
    let bar = |half: [f32; 2], grow: f32, color: [u8; 4]| Quad {
        rect: [
            middle[0] - half[0] - grow,
            middle[1] - half[1] - grow,
            middle[0] + half[0] + grow,
            middle[1] + half[1] + grow,
        ],
        uv: Quad::SOLID,
        color,
    };
    let (edge, dark, light) = (CROSSHAIR_EDGE * scale, [0, 0, 0, 140], [255, 255, 255, 230]);
    vec![
        bar([long, wide], edge, dark),
        bar([wide, long], edge, dark),
        bar([long, wide], 0.0, light),
        bar([wide, long], 0.0, light),
    ]
}

/// The status line at the bottom left of the frame.
fn status_line(text: &str) -> Shown {
    let mut line = Shown::text(text, 13.0, Color([255, 255, 255, 200]));
    line.padding = 6.0;
    line.background = Some(Color([0x18, 0x1a, 0x22, 0xa0]));
    Shown {
        width: None,
        height: None,
        grow: 0.0,
        padding: 8.0,
        background: None,
        content: ShownContent::Boxes {
            direction: Direction::Column,
            gap: 0.0,
            align: Align::Start,
            justify: Align::End,
            children: vec![line],
        },
    }
}

impl Hud {
    pub fn new(gpu: &Gpu, format: TextureFormat, screens: Vec<Screen>) -> Self {
        // One atlas each, so that a screen never throws out the glyphs of another.
        Self {
            painters: screens.iter().map(|_| Painter::new()).collect(),
            overlays: screens.iter().map(|_| Overlay::new(gpu, format)).collect(),
            tags: (Painter::new(), Overlay::new(gpu, format)),
            screens,
            keys: false,
            status: String::new(),
            status_layer: (Painter::new(), Overlay::new(gpu, format)),
            crosshair: false,
            crosshair_layer: Overlay::new(gpu, format),
            submits: 0,
        }
    }

    /// What its layers asked the graphics card for, so far.
    #[cfg(test)]
    pub fn made(&self) -> kepler_render::Made {
        let mut made = kepler_render::Made {
            submits: self.submits,
            ..kepler_render::Made::default()
        };
        let layers =
            self.overlays
                .iter()
                .chain([&self.tags.1, &self.crosshair_layer, &self.status_layer.1]);
        for overlay in layers {
            made += overlay.made();
        }
        made
    }

    /// `scale` is pixels per point, as a window's scale factor. All layers go in one submit: on
    /// macOS each one costs Metal objects (#817).
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        frame: &Frame,
        world: &World<'_>,
        values: &Values,
        scale: f32,
    ) {
        let mut batch = Batch::new(gpu, frame);
        let (painter, overlay) = &mut self.tags;
        let quads = painter.paint_tags(
            world.tags,
            world.view,
            world.occluders,
            frame.size(),
            scale,
            |change| match change {
                AtlasChange::Resize(size) => overlay.resize_atlas(gpu, size),
                AtlasChange::Write { at, size, pixels } => {
                    overlay.write_atlas(gpu, at, size, pixels);
                }
            },
        );
        batch.draw(overlay, &quads);
        let quads = if self.crosshair {
            crosshair(frame.size(), scale)
        } else {
            vec![]
        };
        batch.draw(&mut self.crosshair_layer, &quads);
        let mut values = values.clone();
        values.set_flag(KEYS, self.keys);
        let parts = self.screens.iter().zip(&mut self.painters);
        for ((screen, painter), overlay) in parts.zip(&mut self.overlays) {
            let shown = screen.show(&values);
            let quads = painter.paint(shown.as_ref(), frame.size(), scale, |change| match change {
                AtlasChange::Resize(size) => overlay.resize_atlas(gpu, size),
                AtlasChange::Write { at, size, pixels } => {
                    overlay.write_atlas(gpu, at, size, pixels);
                }
            });
            batch.draw(overlay, &quads);
        }
        let (painter, overlay) = &mut self.status_layer;
        let shown = (!self.status.is_empty()).then(|| status_line(&self.status));
        let quads = painter.paint(shown.as_ref(), frame.size(), scale, |change| match change {
            AtlasChange::Resize(size) => overlay.resize_atlas(gpu, size),
            AtlasChange::Write { at, size, pixels } => overlay.write_atlas(gpu, at, size, pixels),
        });
        batch.draw(overlay, &quads);
        if batch.submit() {
            self.submits += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_arena::SCREENS;

    #[test]
    fn the_screens_of_arena_are_valid() {
        let screens = read(&SCREENS, "ui/").unwrap();
        let names: Vec<&str> = screens.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["End", "Hud", "Keys", "Settings"]);
    }

    /// On a device that draws nothing. wgpu still checks each call.
    #[test]
    fn each_screen_is_drawn_also_with_the_menu_open() {
        let gpu = Gpu::noop();
        let canvas = kepler_render::Canvas::new(&gpu, [320, 200]);
        let format = kepler_render::Canvas::FORMAT;
        let mut hud = Hud::new(&gpu, format, read(&SCREENS, "ui/").unwrap());
        let mut values = Values::default();
        values.set_flag("won", true);
        use crate::show::Controls as _;
        let setup = kepler_arena::Setup::from_texts(&kepler_arena::DOCUMENTS).unwrap();
        let view = crate::follow::Follow::new(&setup).view();
        let tag = Tag {
            at: kepler_math::Vec3::ZERO,
            lift: 0.0,
            wrap: 100.0,
            shown: kepler_ui::Shown::text("Grr", 16.0, kepler_ui::WHITE),
            edges: kepler_ui::Edges::Hide,
            occlusion: kepler_ui::Occlusion::Ignore,
        };
        let world = World {
            tags: &[tag],
            view: &view,
            occluders: &[],
        };
        hud.draw(&gpu, &canvas.frame(), &world, &values, 1.0);
        hud.keys = true;
        for flag in ["settings", "lowOn", "atHigh"] {
            values.set_flag(flag, true);
        }
        hud.status = "Playing | tick 12 | 00000000deadbeef | 8.0 ms".into();
        hud.draw(&gpu, &canvas.frame(), &world, &values, 2.0);
    }

    #[test]
    fn the_crosshair_is_a_cross_in_the_middle() {
        for (size, scale) in [([320, 200], 1.0), ([1921, 1080], 2.0)] {
            let quads = crosshair(size, scale);
            assert_eq!(quads.len(), 4);
            let middle = [size[0] as f32 / 2.0, size[1] as f32 / 2.0];
            for quad in &quads {
                let [left, top, right, bottom] = quad.rect;
                assert!(((left + right) / 2.0 - middle[0]).abs() < 1e-3, "{quad:?}");
                assert!(((top + bottom) / 2.0 - middle[1]).abs() < 1e-3, "{quad:?}");
                assert_eq!(quad.uv, Quad::SOLID);
            }
            // The light bars go across and up, over their dark edges.
            let [across, up] = [&quads[2], &quads[3]].map(|q| {
                let [left, top, right, bottom] = q.rect;
                [right - left, bottom - top]
            });
            let (long, wide) = (CROSSHAIR[0] * 2.0 * scale, CROSSHAIR[1] * 2.0 * scale);
            assert_eq!(across, [long, wide]);
            assert_eq!(up, [wide, long]);
            assert_eq!(quads[0].color[..3], [0, 0, 0]);
            assert_eq!(quads[2].color[..3], [255, 255, 255]);
            let edge = quads[0].rect[2] - quads[2].rect[2];
            assert!((edge - CROSSHAIR_EDGE * scale).abs() < 1e-3);
        }
    }

    #[test]
    fn the_crosshair_shows_only_while_the_mouse_looks() {
        let gpu = Gpu::noop();
        let canvas = kepler_render::Canvas::new(&gpu, [320, 200]);
        let mut hud = Hud::new(&gpu, kepler_render::Canvas::FORMAT, vec![]);
        use crate::show::Controls as _;
        let setup = kepler_arena::Setup::from_texts(&kepler_arena::DOCUMENTS).unwrap();
        let view = crate::follow::Follow::new(&setup).view();
        let world = World {
            tags: &[],
            view: &view,
            occluders: &[],
        };
        let values = Values::default();
        hud.draw(&gpu, &canvas.frame(), &world, &values, 1.0);
        assert_eq!(hud.made().submits, 0, "nothing to draw");
        hud.crosshair = true;
        hud.draw(&gpu, &canvas.frame(), &world, &values, 1.0);
        let made = hud.made();
        assert_eq!(made.submits, 1);
        assert!(made.uploads > 0, "{made:?}");
    }

    /// The status changes on every frame, more often than the window changes it. Each frame
    /// submits once for all layers, and after the first frames asks for no new buffer, texture or
    /// bind group (#817).
    #[test]
    fn a_changing_status_keeps_what_it_asked_the_card_for_bounded() {
        let gpu = Gpu::noop();
        let canvas = kepler_render::Canvas::new(&gpu, [320, 200]);
        let format = kepler_render::Canvas::FORMAT;
        let mut hud = Hud::new(&gpu, format, read(&SCREENS, "ui/").unwrap());
        use crate::show::Controls as _;
        let setup = kepler_arena::Setup::from_texts(&kepler_arena::DOCUMENTS).unwrap();
        let view = crate::follow::Follow::new(&setup).view();
        let world = World {
            tags: &[],
            view: &view,
            occluders: &[],
        };
        let values = Values::default();
        let frame = |hud: &mut Hud, n: u32| {
            hud.status = format!("Playing | tick {n} | {:016x} | 8.{} ms", n * 7919, n % 10);
            hud.draw(&gpu, &canvas.frame(), &world, &values, 1.0);
        };
        // Long enough for every digit to be in the atlas.
        for n in 0..100 {
            frame(&mut hud, n);
        }
        let warm = hud.made();
        assert_eq!(warm.submits, 100);
        let frames = 1000;
        for n in 100..100 + frames {
            frame(&mut hud, n);
        }
        let made = hud.made();
        assert_eq!(made.submits - warm.submits, frames, "one submit a frame");
        assert_eq!(made.buffers, warm.buffers);
        assert_eq!(made.textures, warm.textures);
        assert_eq!(made.bind_groups, warm.bind_groups);
        // The quads and the atlas of the status, and those of a screen whose text changes.
        // The quads of the status, and now and then a rectangle of its atlas. Before #817 each
        // layer uploaded its quads and size every frame, and each new glyph on its own.
        assert!(
            made.uploads - warm.uploads <= 2 * frames,
            "{} uploads in {frames} frames",
            made.uploads - warm.uploads
        );
        // The same status again changes nothing on the card, and still draws.
        hud.draw(&gpu, &canvas.frame(), &world, &values, 1.0);
        assert_eq!(hud.made().uploads, made.uploads);
        assert_eq!(hud.made().submits, made.submits + 1);
    }

    #[test]
    fn a_wrong_screen_names_its_file_and_place() {
        let text = r#"{ "kind": "Screen", "name": "Hud", "root": { "text": "{helth}" } }"#;
        let why = read(&[("hud.json", text)], "ui/").unwrap_err();
        assert!(why.contains("ui/hud.json#/root/text: "), "{why}");
        assert!(why.contains("no value `helth`"), "{why}");
    }
}
