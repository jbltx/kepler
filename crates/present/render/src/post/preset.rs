//! Quality presets as data: a game's `presets.toml`, next to its `post.toml`. The engine ships
//! none. A game names its own, such as "low" and "high", or "phone" and "desktop":
//!
//! ```toml
//! [preset.low]
//! platforms = ["desktop", "web", "android", "ios", "xr"]
//! # Milliseconds that the post stages may spend in a frame of 1920 × 1080, on the web.
//! budget = 1.0
//! render_scale = 0.75
//! samples = 1
//! shadow_views = 12
//! shadow_pages = 1
//! texture_cap = 1024
//! frame_rate = 30
//! # Stages of `post.toml` to turn off, or whose parameters change.
//! stage.gtao = { on = false }
//! stage.bloom = { strength = 0.4 }
//!
//! # What a platform starts with, and single values it changes in every preset.
//! [platform.xr]
//! preset = "low"
//! set = { render_scale = 0.8, samples = 1 }
//! ```
//!
//! [`Presets::check`] loads each preset on each platform it names, and checks it against the
//! budget it declares. [`Renderer::set_preset`](crate::Renderer::set_preset) switches to one while
//! the game runs.

use super::{Listed, Stages};
use crate::Error;
use crate::shadow::{MOST_PAGES, MOST_VIEWS, ShadowBudget};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt;

/// Where a game runs, as the platform layer names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Desktop,
    Web,
    Android,
    Ios,
    Xr,
}

impl Platform {
    pub const ALL: [Self; 5] = [Self::Desktop, Self::Web, Self::Android, Self::Ios, Self::Xr];

    fn name(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Web => "web",
            Self::Android => "android",
            Self::Ios => "ios",
            Self::Xr => "xr",
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The single values of a preset that a platform can change.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Values {
    budget: Option<f32>,
    render_scale: Option<f32>,
    samples: Option<u32>,
    shadow_views: Option<usize>,
    shadow_pages: Option<u32>,
    texture_cap: Option<u32>,
    frame_rate: Option<u32>,
}

impl Values {
    /// `self`, with what `over` gives in its place.
    fn or(&self, over: &Self) -> Self {
        Self {
            budget: over.budget.or(self.budget),
            render_scale: over.render_scale.or(self.render_scale),
            samples: over.samples.or(self.samples),
            shadow_views: over.shadow_views.or(self.shadow_views),
            shadow_pages: over.shadow_pages.or(self.shadow_pages),
            texture_cap: over.texture_cap.or(self.texture_cap),
            frame_rate: over.frame_rate.or(self.frame_rate),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PresetFile {
    /// Where it may run. None: everywhere.
    #[serde(default)]
    platforms: Vec<Platform>,
    budget: Option<f32>,
    render_scale: Option<f32>,
    samples: Option<u32>,
    shadow_views: Option<usize>,
    shadow_pages: Option<u32>,
    texture_cap: Option<u32>,
    frame_rate: Option<u32>,
    /// For a stage of `post.toml`: `on = false`, or parameters.
    #[serde(default)]
    stage: BTreeMap<String, BTreeMap<String, toml::Value>>,
}

impl PresetFile {
    fn values(&self) -> Values {
        Values {
            budget: self.budget,
            render_scale: self.render_scale,
            samples: self.samples,
            shadow_views: self.shadow_views,
            shadow_pages: self.shadow_pages,
            texture_cap: self.texture_cap,
            frame_rate: self.frame_rate,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlatformFile {
    preset: Option<String>,
    #[serde(default)]
    set: Values,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    preset: BTreeMap<String, PresetFile>,
    #[serde(default)]
    platform: BTreeMap<Platform, PlatformFile>,
}

/// One preset on one platform, ready for
/// [`Renderer::set_preset`](crate::Renderer::set_preset).
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: String,
    pub platform: Platform,
    /// The stages of `post.toml` that are on, in its order, with their parameters.
    pub stages: Vec<Listed>,
    /// Milliseconds that the stages may spend in a frame of 1920 × 1080, on the web. `None`:
    /// no check.
    pub budget: Option<f32>,
    /// Of the window's size, for the picture that the scene draws. From 0.25 to 2. The game sizes
    /// its canvas with it.
    pub render_scale: f32,
    /// Samples of each pixel: 1, 2, 4 or 8.
    pub samples: u32,
    pub shadows: ShadowBudget,
    /// The largest side of a picture, in pixels. The game loads its pictures no larger.
    pub texture_cap: u32,
    /// Frames each second that the game aims for.
    pub frame_rate: u32,
}

/// A game's presets, and what each platform starts with.
#[derive(Debug)]
pub struct Presets {
    file: File,
    /// The stages of `post.toml`, before a preset changes them.
    post: Vec<Listed>,
}

impl Presets {
    /// Reads `presets` against the stages of `post`, the game's `post.toml`.
    ///
    /// # Errors
    /// If either file isn't such a list, or a platform starts with a preset that doesn't exist or
    /// doesn't run there.
    pub fn new(presets: &str, post: &str) -> Result<Self, Error> {
        let file: File =
            toml::from_str(presets).map_err(|e| Error::new(format!("presets.toml: {e}")))?;
        for (platform, p) in &file.platform {
            let Some(name) = &p.preset else { continue };
            let Some(preset) = file.preset.get(name) else {
                return Err(Error::new(format!(
                    "presets.toml: {platform} starts with `{name}`, which isn't a preset"
                )));
            };
            if !preset.platforms.is_empty() && !preset.platforms.contains(platform) {
                return Err(Error::new(format!(
                    "presets.toml: {platform} starts with `{name}`, which doesn't run on {platform}"
                )));
            }
        }
        Ok(Self {
            file,
            post: Stages::list(post)?,
        })
    }

    /// The names of the presets, in the order of their names.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.file.preset.keys().map(String::as_str)
    }

    /// What `platform` starts with: the preset it names, or else the first that runs there.
    #[must_use]
    pub fn default_for(&self, platform: Platform) -> Option<&str> {
        let named = self
            .file
            .platform
            .get(&platform)
            .and_then(|p| p.preset.as_deref());
        named.or_else(|| {
            (self.file.preset.iter())
                .find(|(_, p)| p.platforms.is_empty() || p.platforms.contains(&platform))
                .map(|(name, _)| name.as_str())
        })
    }

    /// The platforms that preset `name` may run on.
    fn platforms(&self, preset: &PresetFile) -> Vec<Platform> {
        if preset.platforms.is_empty() {
            Platform::ALL.to_vec()
        } else {
            preset.platforms.clone()
        }
    }

    /// Preset `name` on `platform`, with that platform's changes.
    ///
    /// # Errors
    /// If there is no such preset, it doesn't name the platform, or a value is out of range.
    pub fn get(&self, name: &str, platform: Platform) -> Result<Preset, Error> {
        let fail = |why: String| Error::new(format!("preset `{name}` on {platform}: {why}"));
        let preset = self.file.preset.get(name).ok_or_else(|| {
            let known: Vec<_> = self.names().collect();
            Error::new(format!(
                "there is no preset `{name}`. There are: {}",
                known.join(", ")
            ))
        })?;
        if !self.platforms(preset).contains(&platform) {
            return Err(fail("it doesn't name this platform".into()));
        }
        let over = self.file.platform.get(&platform).map(|p| &p.set);
        let values = over.map_or_else(|| preset.values(), |o| preset.values().or(o));
        let mut stages = vec![];
        for (stage, given) in &self.post {
            let mut given = given.clone();
            let mut on = true;
            for (key, value) in preset.stage.get(stage).into_iter().flatten() {
                match (key.as_str(), value) {
                    ("on", toml::Value::Boolean(b)) => on = *b,
                    #[allow(clippy::cast_possible_truncation)] // A parameter is an f32.
                    (_, toml::Value::Float(f)) => _ = given.insert(key.clone(), *f as f32),
                    #[allow(clippy::cast_precision_loss)]
                    (_, toml::Value::Integer(n)) => _ = given.insert(key.clone(), *n as f32),
                    _ => return Err(fail(format!("`{key}` of `{stage}` isn't a number"))),
                }
            }
            if on {
                stages.push((stage.clone(), given));
            }
        }
        if let Some(stage) = (preset.stage.keys()).find(|s| !self.post.iter().any(|(n, _)| n == *s))
        {
            return Err(fail(format!("post.toml has no stage `{stage}`")));
        }
        let default = ShadowBudget::default();
        let preset = Preset {
            name: name.into(),
            platform,
            stages,
            budget: values.budget,
            render_scale: values.render_scale.unwrap_or(1.0),
            samples: values.samples.unwrap_or(4),
            shadows: ShadowBudget {
                views: values.shadow_views.unwrap_or(default.views),
                pages: values.shadow_pages.unwrap_or(default.pages),
            },
            texture_cap: values.texture_cap.unwrap_or(8192),
            frame_rate: values.frame_rate.unwrap_or(60),
        };
        let p = &preset;
        if !(0.25..=2.0).contains(&p.render_scale) {
            return Err(fail(format!(
                "render_scale {} isn't from 0.25 to 2",
                p.render_scale
            )));
        }
        if ![1, 2, 4, 8].contains(&p.samples) {
            return Err(fail(format!("samples {} isn't 1, 2, 4 or 8", p.samples)));
        }
        if p.shadows.views > MOST_VIEWS || !(1..=MOST_PAGES).contains(&p.shadows.pages) {
            return Err(fail(format!(
                "shadows need at most {MOST_VIEWS} views and 1 to {MOST_PAGES} pages"
            )));
        }
        if !p.texture_cap.is_power_of_two() {
            return Err(fail(format!(
                "texture_cap {} isn't a power of two",
                p.texture_cap
            )));
        }
        if p.frame_rate == 0 {
            return Err(fail("frame_rate is 0".into()));
        }
        if p.budget.is_some_and(|b| b.is_nan() || b < 0.0) {
            return Err(fail("budget isn't 0 or more".into()));
        }
        Ok(preset)
    }

    /// Loads each preset on each platform it names, makes its passes from `stages`, checks them as
    /// [`Chain::new`](super::Chain::new) does, and checks the frame budget: the budgets of the stages that are on, from their `stage.toml`, add up to
    /// no more than the preset's. Gives each preset there is.
    ///
    /// # Errors
    /// The first that fails, and why.
    pub fn check(&self, stages: &Stages) -> Result<Vec<Preset>, Error> {
        let mut all = vec![];
        for (name, file) in &self.file.preset {
            for platform in self.platforms(file) {
                let preset = self.get(name, platform)?;
                let fail =
                    |why: String| Error::new(format!("preset `{name}` on {platform}: {why}"));
                // As the renderer does when it switches to it: a stage set that adds well can still
                // fail the plan, and then the game couldn't switch.
                let passes = preset.passes(stages).map_err(|e| fail(e.to_string()))?;
                if !passes.passes.is_empty() {
                    super::check::plan(&passes).map_err(|e| fail(e.to_string()))?;
                }
                if let Some(budget) = preset.budget {
                    let spent = preset.spent(stages).map_err(|e| fail(e.to_string()))?;
                    if spent > budget {
                        return Err(fail(format!(
                            "its stages take {spent} ms, more than its budget of {budget} ms"
                        )));
                    }
                }
                all.push(preset);
            }
        }
        Ok(all)
    }
}

impl Preset {
    /// The passes of its stages.
    ///
    /// # Errors
    /// As [`Stages::pipeline`].
    pub fn passes(&self, stages: &Stages) -> Result<super::Passes, Error> {
        let mut passes = super::Passes::default();
        for (name, given) in &self.stages {
            stages.add(&mut passes, name, given)?;
        }
        Ok(passes)
    }

    /// Milliseconds that its stages may take together, as their `stage.toml` say.
    ///
    /// # Errors
    /// For a stage without a budget.
    pub fn spent(&self, stages: &Stages) -> Result<f32, Error> {
        self.stages
            .iter()
            .map(|(name, _)| stages.budget(name))
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POST: &str = "
        [[stage]]
        use = \"gtao\"
        [[stage]]
        use = \"bloom\"
        strength = 0.6
        [[stage]]
        use = \"tone_map\"
    ";

    /// Arena's files, read here so that the renderer's tests don't build the game. The frames
    /// gate follows each dependency of the renderer, also those of its tests.
    const ARENA_POST: &str = include_str!("../../../../../games/arena/render/post.toml");
    const ARENA_PRESETS: &str = include_str!("../../../../../games/arena/render/presets.toml");

    fn error(presets: &str) -> String {
        match Presets::new(presets, POST) {
            Err(e) => e.to_string(),
            Ok(p) => p.check(&Stages::built_in()).unwrap_err().to_string(),
        }
    }

    #[test]
    fn arena_has_low_and_high_and_each_passes_on_its_platforms() {
        let presets = Presets::new(ARENA_PRESETS, ARENA_POST).unwrap();
        let checked = presets.check(&Stages::built_in()).unwrap();
        let names: Vec<_> = presets.names().collect();
        assert!(
            names.contains(&"low") && names.contains(&"high"),
            "{names:?}"
        );
        for platform in Platform::ALL {
            let name = presets.default_for(platform).unwrap();
            assert!(
                checked
                    .iter()
                    .any(|p| p.name == name && p.platform == platform)
            );
        }
        // Each one the budget check ran on.
        assert!(checked.iter().all(|p| p.budget.is_some()));
        let xr = presets.get("low", Platform::Xr).unwrap();
        assert_eq!((xr.render_scale, xr.frame_rate), (0.8, 72));
    }

    #[test]
    fn a_preset_turns_stages_off_and_changes_their_parameters() {
        let presets = Presets::new(
            "[preset.low]\nstage.gtao = { on = false }\nstage.bloom = { strength = 1, knee = 0.25 }",
            POST,
        )
        .unwrap();
        let low = presets.get("low", Platform::Web).unwrap();
        let bloom = BTreeMap::from([("knee".to_owned(), 0.25), ("strength".to_owned(), 1.0)]);
        assert_eq!(
            low.stages,
            [
                ("bloom".into(), bloom),
                ("tone_map".into(), BTreeMap::new())
            ]
        );
        assert_eq!(
            (low.samples, low.render_scale, low.frame_rate),
            (4, 1.0, 60)
        );
        assert_eq!(low.shadows, ShadowBudget::default());
        assert_eq!(low.spent(&Stages::built_in()).unwrap(), 1.5);
        // Without a line for it, a platform starts with the first preset that runs there.
        assert_eq!(presets.default_for(Platform::Ios), Some("low"));
    }

    #[test]
    fn a_platform_picks_a_default_and_changes_single_values() {
        let presets = Presets::new(
            "[preset.a]\nsamples = 8\nrender_scale = 1.5\n\
             [preset.b]\nplatforms = [\"desktop\", \"xr\"]\n\
             [platform.xr]\npreset = \"b\"\nset = { samples = 1 }",
            POST,
        )
        .unwrap();
        assert_eq!(presets.default_for(Platform::Xr), Some("b"));
        assert_eq!(presets.default_for(Platform::Web), Some("a"));
        let a = presets.get("a", Platform::Xr).unwrap();
        assert_eq!((a.samples, a.render_scale), (1, 1.5));
        assert_eq!(presets.get("a", Platform::Web).unwrap().samples, 8);
        let e = presets.get("b", Platform::Web).unwrap_err().to_string();
        assert!(
            e.contains("preset `b` on web: it doesn't name this platform"),
            "{e}"
        );
        let e = presets.get("c", Platform::Web).unwrap_err().to_string();
        assert!(e.contains("there is no preset `c`. There are: a, b"), "{e}");
        assert_eq!(presets.check(&Stages::built_in()).unwrap().len(), 7);
    }

    #[test]
    fn the_frame_budget_check_runs_per_preset_and_platform() {
        let e = error("[preset.cheap]\nbudget = 1.0\n");
        assert!(
            e.contains("preset `cheap` on desktop: its stages take 2.9 ms"),
            "{e}"
        );
        let e = error(
            "[preset.cheap]\nbudget = 2.0\nstage.gtao = { on = false }\n\
             [platform.android]\nset = { budget = 0.5 }",
        );
        assert!(
            e.contains("preset `cheap` on android: its stages take 1.5 ms"),
            "{e}"
        );
        let e = error("[preset.cheap]\nbudget = 3.0\n[platform.web]\nset = { budget = -1 }");
        assert!(e.contains("on web: budget isn't 0 or more"), "{e}");
    }

    #[test]
    fn wrong_presets_say_what_is_wrong() {
        for (presets, why) in [
            (
                "[preset.a]\nsamples = 3",
                "on desktop: samples 3 isn't 1, 2, 4 or 8",
            ),
            (
                "[preset.a]\nrender_scale = 0.1",
                "render_scale 0.1 isn't from 0.25 to 2",
            ),
            ("[preset.a]\nshadow_pages = 0", "1 to 8 pages"),
            ("[preset.a]\nshadow_views = 999", "at most 256 views"),
            (
                "[preset.a]\ntexture_cap = 1000",
                "texture_cap 1000 isn't a power of two",
            ),
            ("[preset.a]\nframe_rate = 0", "frame_rate is 0"),
            (
                "[preset.a]\nstage.fog = { on = false }",
                "post.toml has no stage `fog`",
            ),
            (
                "[preset.a]\nstage.bloom = { strength = \"x\" }",
                "`strength` of `bloom` isn't a number",
            ),
            (
                "[preset.a]\nstage.bloom = { glow = 1 }",
                "post stage `bloom`: it has no parameter `glow`",
            ),
            ("[preset.a]\nsize = 1", "unknown field `size`"),
            ("[preset.a]\nplatforms = [\"tv\"]", "unknown variant `tv`"),
            (
                "[platform.web]\npreset = \"z\"",
                "web starts with `z`, which isn't a preset",
            ),
            (
                "[preset.a]\nplatforms = [\"desktop\"]\n[preset.b]\n[platform.web]\npreset = \"a\"",
                "web starts with `a`, which doesn't run on web",
            ),
            (
                "[platform.web]\nset = { stage = 1 }",
                "unknown field `stage`",
            ),
        ] {
            let e = error(presets);
            assert!(e.contains(why), "{presets}: {e}");
        }
        let e = Presets::new("", "[[stage]]").unwrap_err().to_string();
        assert!(e.contains("post.toml: stage 1 says no `use"), "{e}");
    }

    /// A stage whose passes add well but fail the plan that the renderer makes when it switches.
    #[test]
    fn the_check_plans_the_passes_as_the_renderer_does() {
        let stages = Stages::built_in().with_files([
            (
                "stages/stale/stage.toml",
                "budget = 0.1\n[[targets]]\nname = \"never\"\n[[steps]]\nuse = \"pass\"\n\
                 shader = \"stale.wgsl\"\nentry = \"stale\"\nreads = { source = \"never\" }\n\
                 writes = \"color\"\n",
            ),
            (
                "stages/stale/stale.wgsl",
                "@fragment\nfn stale(in: Varying) -> @location(0) vec4f {\n\
                 return nearest(source, in.uv, vec2i(0));\n}\n",
            ),
        ]);
        let post = "[[stage]]\nuse = \"tone_map\"\n[[stage]]\nuse = \"stale\"\n";
        let presets = Presets::new(
            "[preset.off]\nstage.stale = { on = false }\n[preset.on]\nplatforms = [\"web\"]",
            post,
        )
        .unwrap();
        let on = presets.get("on", Platform::Web).unwrap();
        assert!(on.passes(&stages).is_ok());
        let e = presets.check(&stages).unwrap_err().to_string();
        assert!(
            e.contains("preset `on` on web:") && e.contains("reads `stale_never` before"),
            "{e}"
        );
        let off = Presets::new("[preset.off]\nstage.stale = { on = false }", post).unwrap();
        assert_eq!(off.check(&stages).unwrap().len(), 5);
    }

    #[test]
    fn platforms_have_the_names_of_the_platform_layer() {
        let names: Vec<_> = Platform::ALL.iter().map(ToString::to_string).collect();
        assert_eq!(names, ["desktop", "web", "android", "ios", "xr"]);
    }
}
