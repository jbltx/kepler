//! How a game looks after the scene: its post effects, the stages they use, and its quality
//! presets. A project names them in `[presentation]`: `render`, a `post.toml`, with its own stages
//! in `stages/` beside it, and `presets`. Without them, the engine's plain defaults draw.

use crate::Result;
use kepler_render::post::{Passes, Stages};
use kepler_render::{Gpu, Renderer};

/// A game's post effects and quality presets.
#[derive(Clone, Debug, Default)]
pub struct Look {
    /// The text of its `post.toml`. Empty: no post effects.
    post: String,
    /// kepler-render's stages, and the game's own.
    stages: Stages,
    /// The text of its `presets.toml`, if it has one.
    presets: Option<String>,
}

impl Look {
    /// The engine's plain defaults: no post effects and no presets.
    #[must_use]
    pub fn plain() -> Self {
        Self {
            stages: Stages::built_in(),
            ..Self::default()
        }
    }

    /// From the files of a render folder, by their paths in it: `post.toml`, `presets.toml` and
    /// the stages in `stages/`. A file that isn't there is left out.
    #[must_use]
    #[cfg(test)]
    pub fn from_files(files: &[(&str, &str)]) -> Self {
        let file = |name: &str| files.iter().find(|(path, _)| *path == name).map(|f| f.1);
        let stages = files
            .iter()
            .filter(|(path, _)| path.starts_with("stages/"))
            .copied();
        Self {
            post: file("post.toml").unwrap_or_default().to_owned(),
            stages: Stages::built_in().with_files(stages),
            presets: file("presets.toml").map(str::to_owned),
        }
    }

    /// The look that a project in `folder` names in `[presentation]`: `render`, its own stages in
    /// `stages/` beside it, and `presets`.
    ///
    /// # Errors
    /// If a file can't be read.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read(
        folder: &std::path::Path,
        presentation: &kepler_project::Presentation,
    ) -> Result<Self> {
        Self::read_in(&kepler_content::Disk, folder, presentation)
    }

    /// [`read`](Self::read), with the files of `files`.
    ///
    /// # Errors
    /// As [`read`](Self::read).
    pub fn read_in(
        files: &dyn kepler_content::Files,
        folder: &std::path::Path,
        presentation: &kepler_project::Presentation,
    ) -> Result<Self> {
        use kepler_content::Entry;
        // Far more than a settings file or a shader needs.
        const MOST_BYTES: u64 = 1 << 24;
        let text = |path: &std::path::Path| -> Result<String> {
            let failed = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
            let bytes = files.read_whole(path, MOST_BYTES).map_err(|e| failed(&e))?;
            Ok(String::from_utf8(bytes).map_err(|e| failed(&e))?)
        };
        let mut look = Self::plain();
        if let Some(render) = &presentation.render {
            let render = folder.join(render);
            look.post = text(&render)?;
            let beside = render.parent().map(|p| p.join("stages"));
            if let Some(stages) = beside.filter(|s| files.entry(s).ok() == Some(Entry::Folder)) {
                let mut found = vec![];
                // A stage may keep files in folders of its own, such as its shaders.
                let mut folders = vec![stages.clone()];
                while let Some(at) = folders.pop() {
                    for (name, kind) in files.list(&at)? {
                        let path = at.join(name);
                        // Neither a link, which may lead back up, nor a pipe, which may never
                        // end: only real folders and files.
                        if kind == Entry::Folder {
                            folders.push(path);
                        } else if kind == Entry::File
                            && at != stages
                            && let Ok(inside) = path.strip_prefix(&stages)
                        {
                            let name = inside.to_string_lossy().replace('\\', "/");
                            found.push((name, text(&path)?));
                        }
                    }
                }
                // The same order on every machine.
                found.sort();
                let found = found.iter().map(|(p, t)| (p.as_str(), t.as_str()));
                look.stages = look.stages.with_files(found);
            }
        }
        if let Some(presets) = &presentation.presets {
            look.presets = Some(text(&folder.join(presets))?);
        }
        Ok(look)
    }

    /// The stages there are: kepler-render's, and the game's own.
    pub fn stages(&self) -> &Stages {
        &self.stages
    }

    /// The game's `post.toml`, empty without one.
    pub fn config(&self) -> &str {
        &self.post
    }

    /// The game's `presets.toml`, if it has one.
    pub fn presets(&self) -> Option<&str> {
        self.presets.as_deref()
    }

    /// The passes of the post effects.
    ///
    /// # Errors
    /// If `post.toml` or a stage is wrong.
    pub fn passes(&self) -> Result<Passes> {
        Ok(self.stages.pipeline(&self.post)?)
    }

    /// Turns the post effects on or off. If they can't be on, it says why, and the picture goes
    /// on without them. Gives whether they are on. A game without any draws without them.
    pub fn set(&self, renderer: &mut Renderer, gpu: &Gpu, on: bool) -> bool {
        let passes = if on {
            match self.passes() {
                Ok(passes) => Some(passes).filter(|p| !p.passes.is_empty()),
                Err(e) => {
                    crate::window::note(&format!("no post effects: {e}"));
                    None
                }
            }
        } else {
            None
        };
        if let Err(e) = renderer.set_post(gpu, passes.as_ref()) {
            crate::window::note(&format!("no post effects: {e}"));
        }
        renderer.has_post()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_render::Canvas;

    #[test]
    fn a_look_without_post_effects_draws_without_them() {
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        let plain = Look::plain();
        assert!(plain.presets().is_none());
        assert!(!plain.set(&mut renderer, &gpu, true));
        assert!(!Look::from_files(&[]).set(&mut renderer, &gpu, true));
    }

    #[test]
    fn a_render_folder_brings_its_post_effects_presets_and_stages() {
        let stage = "budget = 0.1\n";
        let files = [
            ("post.toml", "[[stage]]\nuse = \"tone_map\"\n"),
            ("presets.toml", "[preset.only]\n"),
            ("stages/mine/stage.toml", stage),
            ("notes.md", "not a stage"),
        ];
        let look = Look::from_files(&files);
        assert_eq!(look.presets(), Some("[preset.only]\n"));
        assert!(look.stages().names().any(|n| n == "mine"));
        assert!(look.stages().names().any(|n| n == "tone_map"));
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        assert!(look.set(&mut renderer, &gpu, true));
        assert!(!look.set(&mut renderer, &gpu, false));
    }

    /// A project's `render` and `presets` reach the renderer, with its own stages. Before, the
    /// player drew every project with the sample's: 4 samples and 40 shadow views.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_project_draws_with_its_own_render_settings_and_presets() {
        use crate::settings::Settings;
        use kepler_render::post::Platform;
        let folder = std::env::temp_dir().join(format!("kepler-look-{}", std::process::id()));
        let files = [
            (
                "project.toml",
                "name = \"looked\"\n[presentation]\nrender = \"render/post.toml\"\n\
                 presets = \"render/presets.toml\"\n",
            ),
            ("render/post.toml", "[[stage]]\nuse = \"tone_map\"\n"),
            (
                "render/presets.toml",
                "[preset.fine]\nsamples = 4\nshadow_views = 20\nshadow_pages = 1\n",
            ),
            ("render/stages/mine/stage.toml", "budget = 0.1\n"),
            // In a folder of the stage's own: it didn't stop the project from loading.
            ("render/stages/nested/shaders/nested.wgsl", "// a shader\n"),
            ("render/stages/nested/stage.toml", "budget = 0.2\n"),
        ];
        for (path, text) in files {
            let path = folder.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let project = kepler_project::load(&folder).unwrap();
        let look = Look::read(&folder, &project.presentation).unwrap();
        assert!(look.stages().names().any(|n| n == "mine"));
        assert!(look.stages().names().any(|n| n == "nested"));
        let mut settings = Settings::new(look, Platform::Desktop).unwrap();
        assert_eq!(settings.preset(), Some("fine"));
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        settings.apply(&mut renderer, &gpu, true);
        assert_eq!(
            (renderer.samples(), renderer.shadow_budget().views),
            (4, 20)
        );
        assert!(renderer.has_post());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// A project that names no `render` and no `presets` runs with the plain defaults.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_project_without_render_settings_runs_with_the_plain_defaults() {
        use crate::settings::Settings;
        use kepler_render::post::Platform;
        let folder = std::env::temp_dir().join(format!("kepler-plain-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("project.toml"), "name = \"plain\"\n").unwrap();
        let project = kepler_project::load(&folder);
        let look = project.map(|p| Look::read(&folder, &p.presentation));
        std::fs::remove_dir_all(&folder).unwrap();
        let look = look.unwrap().unwrap();
        assert_eq!((look.config(), look.presets()), ("", None));
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        let plain = (renderer.samples(), renderer.shadow_budget().views);
        let mut settings = Settings::new(look, Platform::Desktop).unwrap();
        settings.apply(&mut renderer, &gpu, true);
        assert_eq!((renderer.samples(), renderer.shadow_budget().views), plain);
        assert!(!renderer.has_post());
    }

    /// A link in the stages that leads back up, or to a file, is left out: before, the walk
    /// followed it round and round until the path got too long, and the project didn't load.
    #[cfg(unix)]
    #[test]
    fn links_among_the_stages_are_left_out() {
        let folder = std::env::temp_dir().join(format!("kepler-links-{}", std::process::id()));
        let stages = folder.join("render/stages");
        std::fs::create_dir_all(stages.join("mine")).unwrap();
        std::fs::write(folder.join("render/post.toml"), "").unwrap();
        std::fs::write(stages.join("mine/stage.toml"), "budget = 0.1\n").unwrap();
        std::os::unix::fs::symlink(&folder, stages.join("mine/up")).unwrap();
        std::os::unix::fs::symlink(
            stages.join("mine/stage.toml"),
            stages.join("mine/copy.toml"),
        )
        .unwrap();
        let presentation = kepler_project::Presentation {
            render: Some("render/post.toml".into()),
            ..Default::default()
        };
        let look = Look::read(&folder, &presentation);
        std::fs::remove_dir_all(&folder).unwrap();
        let look = look.unwrap();
        assert!(look.stages().names().any(|n| n == "mine"));
        assert!(!look.stages().names().any(|n| n == "up"));
    }
}
