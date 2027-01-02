//! The settings menu of a game: its quality presets, from the `presets.toml` of its [`Look`]. Up
//! and Down choose a preset, Enter or a click switches to it, and the renderer runs it from the
//! next frame on, with no restart. The choice is kept for the next start. A game without presets
//! draws with its post effects and the renderer's plain defaults, and has no menu.

use crate::look::Look;
use kepler_input::Store;
use kepler_render::post::{Platform, Presets};
use kepler_render::{Gpu, Renderer};
use kepler_ui::{Painter, Screen, Values};

/// The part of a game's settings, as [`Store`] has them, that this menu keeps.
const PART: &str = "graphics";
/// The flag that opens the screen `Settings`.
pub const SETTINGS: &str = "settings";

/// Where the game runs.
pub const PLATFORM: Platform = if cfg!(target_arch = "wasm32") {
    Platform::Web
} else {
    Platform::Desktop
};

/// What the store keeps.
#[derive(serde::Serialize, serde::Deserialize)]
struct Kept {
    preset: String,
}

/// The presets, the one chosen, and the one the renderer runs.
pub struct Settings {
    /// `None` for a game without presets.
    presets: Option<Presets>,
    look: Look,
    platform: Platform,
    /// The presets that run on the platform, in the order of their names.
    names: Vec<String>,
    /// Whether the menu shows. Only [`toggle`](Self::toggle) opens it.
    pub open: bool,
    /// The row that Up and Down choose.
    at: usize,
    /// The preset chosen, which the renderer runs from the next frame on.
    on: usize,
    /// What the renderer runs: a preset, and whether with post effects.
    running: Option<(usize, bool)>,
    store: Option<Store>,
    screen: Option<Screen>,
    painter: Painter,
}

/// A preset as the screen names it, such as `Low` for `low`.
fn label(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

impl Settings {
    /// With the platform's default preset, nothing kept, and no menu.
    ///
    /// # Errors
    /// If `presets.toml` is wrong, or no preset runs on `platform`.
    pub fn new(look: Look, platform: Platform) -> crate::Result<Self> {
        let mut settings = Self {
            presets: None,
            look,
            platform,
            names: vec![],
            open: false,
            at: 0,
            on: 0,
            running: None,
            store: None,
            screen: None,
            painter: Painter::new(),
        };
        let Some(text) = settings.look.presets() else {
            return Ok(settings);
        };
        let presets = Presets::new(text, settings.look.config())?;
        settings.names = presets
            .names()
            .filter(|name| presets.get(name, platform).is_ok())
            .map(str::to_owned)
            .collect();
        let default = presets.default_for(platform);
        let on = (settings.names.iter())
            .position(|name| Some(name.as_str()) == default)
            .ok_or_else(|| format!("no preset runs on {platform}"))?;
        (settings.on, settings.at) = (on, on);
        settings.presets = Some(presets);
        Ok(settings)
    }

    /// With the preset of the last run of `game`, and a change kept for the next.
    ///
    /// # Errors
    /// As [`new`](Self::new).
    pub fn kept(look: Look, game: &str, platform: Platform) -> crate::Result<Self> {
        Self::kept_in(look, Store::part(game, 0, PART), platform)
    }

    /// As [`kept`](Self::kept), in `store`. A kept preset that isn't one here any more is
    /// forgotten: the platform's default runs.
    ///
    /// # Errors
    /// As [`new`](Self::new).
    pub fn kept_in(look: Look, store: Store, platform: Platform) -> crate::Result<Self> {
        let mut settings = Self::new(look, platform)?;
        let kept = store
            .read()
            .and_then(|t| serde_json::from_str::<Kept>(&t).ok());
        if let Some(on) = kept.and_then(|k| settings.names.iter().position(|n| *n == k.preset)) {
            (settings.on, settings.at) = (on, on);
        }
        settings.store = Some(store);
        Ok(settings)
    }

    /// The preset chosen, which runs from the next frame on. `None` without presets.
    pub fn preset(&self) -> Option<&str> {
        self.names.get(self.on).map(String::as_str)
    }

    /// With the menu of `screens`, the one named `Settings`, if there is one and there are
    /// presets to choose. Without it, the menu never opens, so it takes no key and no click. The
    /// kept preset still runs.
    #[must_use]
    pub fn with_menu(mut self, screens: &[Screen]) -> Self {
        self.screen = screens
            .iter()
            .find(|s| s.name == "Settings" && !self.names.is_empty())
            .cloned();
        self
    }

    /// Opens the menu, or closes it. Without one, it stays closed.
    pub fn toggle(&mut self) {
        self.open = !self.open && self.screen.is_some();
    }

    /// The flags of the screen: whether it is open, which presets run here, which one is on and
    /// which row is chosen.
    pub fn show(&self, values: &mut Values) {
        values.set_flag(SETTINGS, self.open);
        for (i, name) in self.names.iter().enumerate() {
            values.set_flag(&format!("{name}Here"), true);
            values.set_flag(&format!("{name}On"), i == self.on);
            values.set_flag(&format!("at{}", label(name)), i == self.at);
        }
    }

    /// A key of the player, by its UGAS name, went down. Whether the menu took it: then it is for
    /// nothing else.
    pub fn key(&mut self, name: &str) -> bool {
        if !self.open {
            return false;
        }
        match name {
            "Key.UpArrow" => self.at = self.at.saturating_sub(1),
            "Key.DownArrow" => self.at = (self.at + 1).min(self.names.len().saturating_sub(1)),
            "Key.Enter" | "Key.NumpadEnter" => self.choose(self.at),
            "Key.Escape" => self.open = false,
            _ => return false,
        }
        true
    }

    /// A click at `at`, in pixels of a frame of `size` with `scale` pixels per point. Whether it
    /// was on a preset: then it switches to it, and the click is for nothing else.
    pub fn click(&mut self, at: [f32; 2], size: [u32; 2], scale: f32) -> bool {
        if !self.open {
            return false;
        }
        let mut values = Values::default();
        self.show(&mut values);
        let Some(shown) = self.screen.as_ref().and_then(|s| s.show(&values)) else {
            return false;
        };
        // Anywhere on a preset's row, also beside its name.
        let texts = self.painter.texts_in_boxes(&shown, size, scale);
        let hit = texts.iter().find_map(|(text, rect)| {
            let inside =
                (rect[0]..=rect[2]).contains(&at[0]) && (rect[1]..=rect[3]).contains(&at[1]);
            let row = self.names.iter().position(|name| label(name) == *text);
            row.filter(|_| inside)
        });
        if let Some(row) = hit {
            self.at = row;
            self.choose(row);
        }
        hit.is_some()
    }

    /// Chooses preset `name`, as Enter on its row does.
    ///
    /// # Errors
    /// If it isn't a preset that runs here.
    // A page has no picture without a window, which is all that calls it.
    #[cfg_attr(target_arch = "wasm32", expect(dead_code))]
    pub fn pick(&mut self, name: &str) -> crate::Result {
        let row = self.names.iter().position(|n| n == name).ok_or_else(|| {
            let platform = self.platform;
            if self.names.is_empty() {
                return format!("{name} isn't a preset: the game has none");
            }
            format!(
                "{name} isn't a preset on {platform}. There are: {}",
                self.names.join(", ")
            )
        })?;
        self.at = row;
        self.choose(row);
        Ok(())
    }

    fn choose(&mut self, row: usize) {
        self.on = row;
        let Some(store) = &self.store else { return };
        let kept = Kept {
            preset: self.names[row].clone(),
        };
        let text = serde_json::to_string(&kept).expect("a name is JSON");
        if let Err(why) = store.write(&text) {
            crate::window::note(&why);
        }
    }

    /// Before a frame: switches the renderer to the preset chosen, if it doesn't run it yet. With
    /// `post` false, it runs it without post effects. If the preset can't run, it says why, and
    /// the renderer keeps what it ran. Without presets, only the post effects change.
    pub fn apply(&mut self, renderer: &mut Renderer, gpu: &Gpu, post: bool) {
        if self.running == Some((self.on, post)) {
            return;
        }
        self.running = Some((self.on, post));
        let (Some(presets), Some(name)) = (&self.presets, self.preset()) else {
            self.look.set(renderer, gpu, post);
            return;
        };
        let preset = presets.get(name, self.platform);
        let switched = preset.and_then(|mut preset| {
            if !post {
                preset.stages.clear();
            }
            renderer.set_preset(gpu, &preset, self.look.stages())
        });
        if let Err(e) = switched {
            crate::window::note(&format!("the preset {name} can't run: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_render::Canvas;

    /// A game of the tests, with two presets and a menu. `low` runs everywhere and keeps the
    /// post effects but GTAO; `high` runs on the desktop only.
    const GAME: &str = "two-presets";

    const POST: &str = "[[stage]]\nuse = \"gtao\"\n\n[[stage]]\nuse = \"tone_map\"\n";

    const PRESETS: &str = r#"
[preset.low]
platforms = ["desktop", "web"]
samples = 1
shadow_views = 12
shadow_pages = 1
stage.gtao = { on = false }

[preset.high]
platforms = ["desktop"]
samples = 4
shadow_views = 40
shadow_pages = 2

[platform.desktop]
preset = "high"

[platform.web]
preset = "low"
"#;

    /// The flags that the screen reads.
    const FLAGS: [&str; 7] = [
        SETTINGS, "highHere", "highOn", "atHigh", "lowHere", "lowOn", "atLow",
    ];

    fn look() -> Look {
        Look::from_files(&[("post.toml", POST), ("presets.toml", PRESETS)])
    }

    /// A row of the screen: the preset's name, and `on` beside the one that runs.
    fn row(name: &str) -> String {
        let label = label(name);
        let content = format!(
            r#""direction": "row", "justify": "stretch", "padding": 6, "gap": 12,
            "children": [{{"text": "{label}", "size": 20}},
                         {{"text": "on", "size": 16, "when": "{name}On"}}]"#
        );
        format!(
            r##"{{"when": "{name}Here", "children": [
                {{"when": "at{label}", "background": "#ffffff30", {content}}},
                {{"unless": "at{label}", {content}}}]}}"##
        )
    }

    fn menu() -> Vec<Screen> {
        let text = format!(
            r#"{{"kind": "Screen", "name": "Settings", "root": {{
                "when": "settings", "align": "center", "justify": "center", "children": [
                {{"padding": 24, "gap": 8, "width": 320, "align": "stretch", "children": [
                    {{"text": "Graphics", "size": 32}}, {}, {}]}}]}}}}"#,
            row("high"),
            row("low")
        );
        let names = kepler_ui::Names {
            numbers: &[],
            flags: &FLAGS,
            texts: &[],
        };
        vec![Screen::read("settings.json", &text, &names).unwrap()]
    }

    fn new(platform: Platform) -> Settings {
        Settings::new(look(), platform).unwrap().with_menu(&menu())
    }

    fn kept_in(store: Store, platform: Platform) -> Settings {
        Settings::kept_in(look(), store, platform)
            .unwrap()
            .with_menu(&menu())
    }

    fn folder(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("kepler-settings-{name}-{}", std::process::id()))
    }

    fn flags(settings: &Settings) -> Vec<String> {
        let mut values = Values::default();
        settings.show(&mut values);
        let names = ["settings", "lowOn", "atLow", "highOn", "atHigh"];
        names
            .into_iter()
            .filter(|name| values.flag(name))
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn the_menu_opens_and_switches_the_preset_on_the_next_frame_without_a_restart() {
        let folder = folder("switch");
        let store = || Store::part_in_folder(&folder, GAME, 0, PART);
        let gpu = Gpu::noop();
        let canvas = Canvas::new(&gpu, [320, 200]);
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        let mut settings = kept_in(store(), Platform::Desktop);
        let view = kepler_render::View {
            eye: kepler_math::Vec3::new(0.0, 5.0, 10.0),
            target: kepler_math::Vec3::new(0.0, 0.0, 0.0),
            angle: 0.8,
            to_sun: kepler_math::Vec3::new(-0.5, 1.0, 0.35),
            shadows: 15.0,
            sight: 80.0,
        };
        let draw = |renderer: &mut Renderer, settings: &mut Settings| {
            settings.apply(renderer, &gpu, true);
            renderer.draw(&gpu, &canvas.frame(), &view, &[]);
        };
        draw(&mut renderer, &mut settings);
        // The desktop starts with high: 4 samples, 40 shadow views and every stage.
        assert_eq!(settings.preset(), Some("high"));
        assert_eq!(
            (renderer.samples(), renderer.shadow_budget().views),
            (4, 40)
        );
        assert!(renderer.has_post());

        // Closed, the menu takes no key.
        assert!(!settings.key("Key.DownArrow"));
        settings.open = true;
        assert_eq!(flags(&settings), ["settings", "highOn", "atHigh"]);
        assert!(settings.key("Key.DownArrow"));
        assert_eq!(flags(&settings), ["settings", "atLow", "highOn"]);
        // Choosing a row switches nothing yet.
        draw(&mut renderer, &mut settings);
        assert_eq!(renderer.samples(), 4);
        assert!(settings.key("Key.Enter"));
        assert_eq!(flags(&settings), ["settings", "lowOn", "atLow"]);
        draw(&mut renderer, &mut settings);
        assert_eq!(
            (renderer.samples(), renderer.shadow_budget().views),
            (1, 12)
        );
        assert!(renderer.has_post(), "low keeps the stages but GTAO");

        // Kept for the next start.
        let next = kept_in(store(), Platform::Desktop);
        assert_eq!(next.preset(), Some("low"));
        assert_eq!(flags(&next), ["lowOn", "atLow"]);
        assert!(settings.key("Key.Escape"));
        assert!(!settings.open);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_click_on_a_preset_switches_to_it() {
        let folder = folder("click");
        let store = || Store::part_in_folder(&folder, GAME, 0, PART);
        let mut settings = kept_in(store(), Platform::Desktop);
        let (size, scale) = ([1280, 800], 2.0);
        let mut values = Values::default();
        settings.open = true;
        settings.show(&mut values);
        let shown = settings.screen.as_ref().unwrap().show(&values).unwrap();
        let texts = Painter::new().texts(&shown, size, scale);
        let low = texts.iter().find(|(text, _)| text == "Low").unwrap().1;
        let middle = [(low[0] + low[2]) / 2.0, (low[1] + low[3]) / 2.0];
        // Beside the menu, and on its title, nothing changes.
        assert!(!settings.click([1.0, 1.0], size, scale));
        let title = texts.iter().find(|(text, _)| text == "Graphics").unwrap().1;
        assert!(!settings.click([title[0] + 1.0, title[1] + 1.0], size, scale));
        assert_eq!(settings.preset(), Some("high"));
        // On the row of Low, in its padding left of the name and above it.
        let row = settings
            .painter
            .texts_in_boxes(&shown, size, scale)
            .into_iter()
            .find(|(text, _)| text == "Low")
            .unwrap()
            .1;
        assert!(
            row[0] + 4.0 < low[0] && row[1] + 4.0 < low[1],
            "{row:?} {low:?}"
        );
        let beside = [row[0] + 2.0, middle[1]];
        assert!(settings.click(beside, size, scale));
        assert_eq!(settings.preset(), Some("low"));
        settings.pick("high").unwrap();
        assert!(settings.click([middle[0], row[1] + 1.0], size, scale));
        assert_eq!(settings.preset(), Some("low"));
        settings.pick("high").unwrap();
        assert!(settings.click(middle, size, scale));
        assert_eq!(settings.preset(), Some("low"));
        assert_eq!(kept_in(store(), Platform::Desktop).preset(), Some("low"));
        // A closed menu takes no click.
        settings.open = false;
        assert!(!settings.click(middle, size, scale));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_web_lists_only_its_presets_and_forgets_one_that_isnt_there() {
        let folder = folder("web");
        let store = Store::part_in_folder(&folder, GAME, 0, PART);
        store.write(r#"{"preset":"high"}"#).unwrap();
        let mut web = kept_in(store, Platform::Web);
        assert_eq!(web.names, ["low"]);
        assert_eq!(web.preset(), Some("low"));
        web.toggle();
        assert!(web.open);
        // The screen shows only low: high has no row, so no click can hit it.
        let mut values = Values::default();
        web.show(&mut values);
        let shown = web.screen.as_ref().unwrap().show(&values).unwrap();
        let texts: Vec<String> = Painter::new()
            .texts(&shown, [1280, 800], 1.0)
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        assert!(texts.contains(&"Low".to_owned()), "{texts:?}");
        assert!(!texts.contains(&"High".to_owned()), "{texts:?}");
        assert!(web.key("Key.DownArrow") && web.key("Key.UpArrow") && web.key("Key.Enter"));
        let why = web.pick("high").unwrap_err().to_string();
        assert_eq!(why, "high isn't a preset on web. There are: low");
        assert_eq!(web.preset(), Some("low"));
        // No preset applies without post effects: the stages go, the rest stays.
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        web.apply(&mut renderer, &gpu, false);
        assert!(!renderer.has_post());
        assert_eq!(renderer.samples(), 1);
        web.apply(&mut renderer, &gpu, true);
        assert!(renderer.has_post());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// A game without presets draws with the renderer's plain defaults, and with its post
    /// effects if it has some. It has no menu to open.
    #[test]
    fn a_game_without_presets_runs_with_the_plain_defaults() {
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        let plain = (renderer.samples(), renderer.shadow_budget().views);
        let mut settings = Settings::new(Look::plain(), Platform::Desktop)
            .unwrap()
            .with_menu(&menu());
        assert_eq!(settings.preset(), None);
        settings.toggle();
        assert!(!settings.open);
        assert!(!settings.key("Key.DownArrow"));
        settings.apply(&mut renderer, &gpu, true);
        assert_eq!((renderer.samples(), renderer.shadow_budget().views), plain);
        assert!(!renderer.has_post());
        let why = settings.pick("high").unwrap_err().to_string();
        assert_eq!(why, "high isn't a preset: the game has none");

        let post = [("post.toml", "[[stage]]\nuse = \"tone_map\"\n")];
        let mut settings = Settings::new(Look::from_files(&post), Platform::Web).unwrap();
        settings.apply(&mut renderer, &gpu, true);
        assert!(renderer.has_post());
        settings.apply(&mut renderer, &gpu, false);
        assert!(!renderer.has_post());
        assert_eq!(renderer.samples(), plain.0);
    }

    /// Each preset gets a row in the screen, and sets only flags that the screen can read.
    #[test]
    fn each_preset_has_its_row_and_flags() {
        let settings = new(Platform::Desktop);
        assert_eq!(settings.names, ["high", "low"]);
        let mut values = Values::default();
        let mut settings = settings;
        settings.open = true;
        settings.show(&mut values);
        let shown = settings.screen.as_ref().unwrap().show(&values).unwrap();
        let texts: Vec<String> = Painter::new()
            .texts(&shown, [1280, 800], 1.0)
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        for name in &settings.names {
            assert!(texts.contains(&label(name)), "{name}: {texts:?}");
            let flags = [
                format!("{name}Here"),
                format!("{name}On"),
                format!("at{}", label(name)),
            ];
            for flag in flags {
                assert!(FLAGS.contains(&flag.as_str()), "{flag}");
            }
        }
        assert_eq!(label(""), "");
    }

    /// A window without the screen `Settings`, such as the pile demo, has no menu to open: G
    /// opens nothing, and no key or click goes to it.
    #[test]
    fn without_the_screen_the_menu_never_opens() {
        let mut settings = Settings::new(look(), Platform::Desktop).unwrap();
        settings.toggle();
        assert!(!settings.open);
        assert!(!settings.key("Key.DownArrow") && !settings.key("Key.Enter"));
        assert!(!settings.click([640.0, 400.0], [1280, 800], 1.0));
        assert_eq!(settings.preset(), Some("high"));
        // With the screen, G opens it and closes it again.
        let mut settings = new(Platform::Desktop);
        settings.toggle();
        assert!(settings.open);
        settings.toggle();
        assert!(!settings.open);
    }
}
