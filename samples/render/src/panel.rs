//! The panel over the picture: what the sample shows, its switches with their keys, its dials and
//! the split screen. It draws with the game UI of the engine, so it looks the same in a window and
//! in a browser.

use crate::{Kind, Sample, State};
use kepler_render::{Frame, Gpu, Overlay};
use kepler_ui::{Align, AtlasChange, Color, Direction, Painter, Shown, ShownContent};
use wgpu::TextureFormat;

const WHITE: Color = Color([255, 255, 255, 255]);
const DIM: Color = Color([255, 255, 255, 160]);
const ON: Color = Color([140, 230, 140, 255]);
const BACK: Color = Color([16, 18, 24, 200]);

/// The lines of the panel, from the top. Each says its key first.
#[must_use]
pub fn lines(sample: &Sample, state: &State, error: Option<&str>) -> Vec<(String, Color)> {
    let mut lines = vec![
        (sample.title.to_owned(), WHITE),
        (sample.about.to_owned(), DIM),
    ];
    for (i, t) in sample.toggles.iter().enumerate() {
        let on = state.is_on(t.id);
        let kind = match t.kind {
            Kind::Stage => "stage",
            Kind::Scene => "scene",
            Kind::Culling => "renderer",
            Kind::End(_) => "view",
        };
        let word = if on { "on" } else { "off" };
        let color = if on { ON } else { DIM };
        lines.push((format!("{}   {}: {word}   ({kind})", i + 1, t.label), color));
    }
    for (i, d) in sample.dials.iter().enumerate() {
        let value = state.dials.get(&(d.stage, d.parameter)).unwrap_or(&d.start);
        let keys = DIAL_KEYS.get(i).map_or("", |k| k.2);
        lines.push((format!("{keys}   {}: {value:.2}", d.label), WHITE));
    }
    let split = match state.split {
        Some(id) => format!("Tab   split: left without {id}, right with it"),
        None => "Tab   split screen: off".to_owned(),
    };
    lines.push((split, WHITE));
    lines.push(("Drag to turn, wheel to zoom, H hides this".to_owned(), DIM));
    for note in &sample.notes {
        lines.push(((*note).to_owned(), DIM));
    }
    if let Some(e) = error {
        lines.push((
            format!("Post effects off: {e}"),
            Color([255, 140, 120, 255]),
        ));
    }
    lines
}

/// The keys of each dial: down, up, and how the panel says them.
pub const DIAL_KEYS: [(char, char, &str); 2] = [('[', ']', "[ ]"), (';', '\'', "; '")];

/// Draws [`lines`] in a box at the top left.
pub struct Panel {
    painter: Painter,
    overlay: Overlay,
}

impl Panel {
    #[must_use]
    pub fn new(gpu: &Gpu, format: TextureFormat) -> Self {
        Self {
            painter: Painter::new(),
            overlay: Overlay::new(gpu, format),
        }
    }

    /// `scale` is pixels per point, as a window's scale factor.
    pub fn draw(&mut self, gpu: &Gpu, frame: &Frame, lines: &[(String, Color)], scale: f32) {
        let children = lines
            .iter()
            .enumerate()
            .map(|(i, (text, color))| Shown::text(text, if i == 0 { 22.0 } else { 15.0 }, *color))
            .collect();
        let panel = Shown {
            width: Some(440.0),
            height: None,
            grow: 0.0,
            padding: 12.0,
            background: Some(BACK),
            content: boxes(Direction::Column, 4.0, children),
        };
        let root = Shown {
            width: None,
            height: None,
            grow: 0.0,
            padding: 12.0,
            background: None,
            content: boxes(Direction::Column, 0.0, vec![panel]),
        };
        let overlay = &mut self.overlay;
        let quads = self
            .painter
            .paint(Some(&root), frame.size(), scale, |change| match change {
                AtlasChange::Resize(size) => overlay.resize_atlas(gpu, size),
                AtlasChange::Write { at, size, pixels } => {
                    overlay.write_atlas(gpu, at, size, pixels);
                }
            });
        overlay.draw(gpu, frame, &quads);
    }
}

fn boxes(direction: Direction, gap: f32, children: Vec<Shown>) -> ShownContent {
    ShownContent::Boxes {
        direction,
        gap,
        align: Align::Start,
        justify: Align::Start,
        children,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples;

    #[test]
    fn the_panel_names_each_switch_with_its_key_and_state() {
        for sample in samples::all() {
            let mut state = State::new(&sample);
            let text: Vec<String> = lines(&sample, &state, None)
                .into_iter()
                .map(|l| l.0)
                .collect();
            assert_eq!(text[0], sample.title);
            for (i, t) in sample.toggles.iter().enumerate() {
                let word = if t.on { "on" } else { "off" };
                let line = format!("{}   {}: {word}", i + 1, t.label);
                assert!(text.iter().any(|l| l.starts_with(&line)), "{line}");
            }
            state.next_split(&sample);
            let text = lines(&sample, &state, Some("broken"))
                .into_iter()
                .map(|l| l.0);
            let text: Vec<String> = text.collect();
            assert!(text.iter().any(|l| l.contains(sample.compare)), "{text:?}");
            assert!(text.last().unwrap().contains("broken"));
            assert!(sample.dials.len() <= DIAL_KEYS.len(), "{}", sample.name);
        }
    }

    #[test]
    fn the_panel_draws_on_a_device_that_draws_nothing() {
        let gpu = Gpu::noop();
        let canvas = kepler_render::Canvas::new(&gpu, [640, 360]);
        let mut panel = Panel::new(&gpu, kepler_render::Canvas::FORMAT);
        for sample in samples::all() {
            let state = State::new(&sample);
            panel.draw(&gpu, &canvas.frame(), &lines(&sample, &state, None), 1.0);
        }
    }
}
