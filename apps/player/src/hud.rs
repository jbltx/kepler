//! The screens of a game, such as arena's `ui/hud.json`, over the picture. They read values that
//! the show takes from the state, and change nothing.

use kepler_render::{Frame, Gpu, Overlay};
use kepler_ui::{AtlasChange, Names, Painter, Screen, Values};
use wgpu::TextureFormat;

/// What arena's screens can show. [`ArenaShow`](crate::arena::ArenaShow) fills them in.
pub const NAMES: Names<'static> = Names {
    numbers: &[
        "health",
        "maxHealth",
        "mana",
        "maxMana",
        // Seconds until the fireball can fly again.
        "cooldown",
        // From 0 to 1: how much of the cooldown is over.
        "cooldownOver",
    ],
    flags: &[
        "won", "lost", "casting", "cooling", "ready", "noMana", "burning", "keys",
    ],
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

/// Draws screens over a frame.
pub struct Hud {
    screens: Vec<Screen>,
    painters: Vec<Painter>,
    overlays: Vec<Overlay>,
    /// Whether the menu of keys is open.
    pub keys: bool,
}

impl Hud {
    pub fn new(gpu: &Gpu, format: TextureFormat, screens: Vec<Screen>) -> Self {
        // One atlas each, so that a screen never throws out the glyphs of another.
        Self {
            painters: screens.iter().map(|_| Painter::new()).collect(),
            overlays: screens.iter().map(|_| Overlay::new(gpu, format)).collect(),
            screens,
            keys: false,
        }
    }

    /// `scale` is pixels per point, as a window's scale factor.
    pub fn draw(&mut self, gpu: &Gpu, frame: &Frame, values: &Values, scale: f32) {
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
            overlay.draw(gpu, frame, &quads);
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
        assert_eq!(names, ["End", "Hud", "Keys"]);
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
        hud.draw(&gpu, &canvas.frame(), &values, 1.0);
        hud.keys = true;
        hud.draw(&gpu, &canvas.frame(), &values, 2.0);
    }

    #[test]
    fn a_wrong_screen_names_its_file_and_place() {
        let text = r#"{ "kind": "Screen", "name": "Hud", "root": { "text": "{helth}" } }"#;
        let why = read(&[("hud.json", text)], "ui/").unwrap_err();
        assert!(why.contains("ui/hud.json#/root/text: "), "{why}");
        assert!(why.contains("no value `helth`"), "{why}");
    }
}
