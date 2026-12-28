//! Draws a screen with the graphics card and reads it back. A machine without one skips this, and
//! says so.

use kepler_render::{Canvas, Gpu, Overlay};
use kepler_ui::{AtlasChange, Names, Painter, Screen, Values};
use std::io::Write;

const SIZE: [u32; 2] = [320, 200];

const NAMES: Names<'static> = Names {
    numbers: &["health"],
    flags: &["won"],
};

fn gpu() -> Option<Gpu> {
    match pollster::block_on(Gpu::new()) {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "SKIPPED a test that draws: {e}");
            None
        }
    }
}

/// Red, green and blue of each pixel, by rows.
fn draw(gpu: &Gpu, painter: &mut Painter, overlay: &mut Overlay, values: &Values) -> Vec<[u8; 3]> {
    let screen = Screen::read(
        "hud.json",
        r##"{ "kind": "Screen", "name": "Hud", "root": {
            "align": "center", "justify": "center", "background": "#000000",
            "children": [{ "text": "Health {health}", "size": 40, "color": "#ffff00" }]
        } }"##,
        &NAMES,
    )
    .unwrap();
    let canvas = Canvas::new(gpu, SIZE);
    let quads = painter.paint(
        screen.show(values).as_ref(),
        SIZE,
        1.0,
        |change| match change {
            AtlasChange::Resize(size) => overlay.resize_atlas(gpu, size),
            AtlasChange::Write { at, size, pixels } => overlay.write_atlas(gpu, at, size, pixels),
        },
    );
    overlay.draw(gpu, &canvas.frame(), &quads);
    let picture = canvas.read(gpu).unwrap();
    picture.chunks(4).map(|p| [p[0], p[1], p[2]]).collect()
}

/// Left, top, right and bottom of the yellow pixels.
fn yellow(picture: &[[u8; 3]]) -> Option<[usize; 4]> {
    let width = SIZE[0] as usize;
    let mut found: Option<[usize; 4]> = None;
    for (i, [r, g, b]) in picture.iter().enumerate() {
        if *r > 128 && *g > 128 && *b < 64 {
            let (x, y) = (i % width, i / width);
            let f = found.get_or_insert([x, y, x, y]);
            *f = [f[0].min(x), f[1].min(y), f[2].max(x), f[3].max(y)];
        }
    }
    found
}

#[test]
fn a_text_is_drawn_where_it_is_laid_out_and_changes_with_its_value() {
    let Some(gpu) = gpu() else { return };
    let mut painter = Painter::new();
    let mut overlay = Overlay::new(&gpu, Canvas::FORMAT);
    let mut values = Values::default();
    values.set_number("health", 7.0);
    let short = draw(&gpu, &mut painter, &mut overlay, &values);
    let [left, top, right, bottom] = yellow(&short).expect("some text");
    // In the middle, about as large as asked.
    let middle = [(left + right) / 2, (top + bottom) / 2];
    assert!(
        middle[0].abs_diff(160) < 6 && middle[1].abs_diff(100) < 10,
        "{middle:?}"
    );
    assert!((20..40).contains(&(bottom - top)), "{top} {bottom}");
    // Only text is yellow, and the rest is the black background.
    let yellow_pixels = short.iter().filter(|p| p[0] > 128 && p[2] < 64).count();
    assert!(yellow_pixels > 300, "{yellow_pixels}");
    assert_eq!(short[0], [0, 0, 0]);

    values.set_number("health", 1000.0);
    let long = draw(&gpu, &mut painter, &mut overlay, &values);
    let [l, _, r, _] = yellow(&long).unwrap();
    assert!(r - l > right - left + 40, "more digits are wider: {l} {r}");
}
