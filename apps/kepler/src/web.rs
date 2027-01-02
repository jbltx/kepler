//! What a web page needs to play a project: the files that the player reads, and nothing else of
//! the folder. `kepler build --web` writes them for any web server, and `kepler play --hub` serves
//! them itself. The page reads the list [`LIST`], then each file of it from the folder [`FILES`].
//!
//! A project can hold files that nobody else should see, such as a token in `.kepler`. So this
//! takes only the files that the project names and the loader opens, and never a hidden one or one
//! behind a link.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    io, iter,
    path::{Component, Path, PathBuf},
};

use kepler_content::{Disk, Entry, Files};
use kepler_project::{Project, Shows};

use crate::{play::Failure, play::wrong, project::Folder};

/// The list of the files, as JSON: their paths in the project, with `/` in between.
pub const LIST: &str = "project.json";
/// The folder of the files beside the list.
pub const FILES: &str = "project";
/// Where the cooked module of a block is whose code is a script crate: a browser can't cook.
/// `apps/player/src/project.rs` reads it there.
const COOKED: &str = "cooked";
/// Stands for a folder that holds no file for the page. The loader checks that a folder which the
/// project names is there, and a page knows a folder only by its files.
const EMPTY: &str = ".empty";
/// Far more than a file of a game needs.
const MOST_BYTES: u64 = 1 << 30;

/// The disk, which remembers what was looked at.
#[derive(Default)]
struct Watched {
    files: RefCell<BTreeSet<PathBuf>>,
    folders: RefCell<BTreeSet<PathBuf>>,
}

impl Files for Watched {
    fn entry(&self, path: &Path) -> io::Result<Entry> {
        let entry = Disk.entry(path)?;
        match entry {
            Entry::File => self.files.borrow_mut().insert(path.into()),
            Entry::Folder => self.folders.borrow_mut().insert(path.into()),
            Entry::Link | Entry::Other => false,
        };
        Ok(entry)
    }

    fn read(&self, path: &Path, limit: u64) -> io::Result<Vec<u8>> {
        let bytes = Disk.read(path, limit)?;
        self.files.borrow_mut().insert(path.into());
        Ok(bytes)
    }

    fn list(&self, path: &Path) -> io::Result<Vec<(String, Entry)>> {
        Disk.list(path)
    }
}

/// The files of the project in `folder` for a page, by their paths in it, with `/` in between, and
/// the modules of `code`, which are those of the same project.
///
/// # Errors
/// What is wrong with the project, or a file that it names but that a page must not get.
pub fn files(folder: &Path, code: &Folder) -> Result<BTreeMap<String, Vec<u8>>, Failure> {
    let (project, mut files) = named(folder)?;
    for block in &project.blocks {
        let (Some(from), Some(bytes)) = (&block.code, code.module(&block.name)) else {
            continue;
        };
        if from.file_name().is_some_and(|name| name == "Cargo.toml") {
            files.insert(format!("{COOKED}/{}.wasm", block.name), bytes.to_vec());
        }
    }
    Ok(files)
}

/// The project in `folder`, and the files of it that the player reads, by their paths in it, with
/// `/` in between: its data without the rest of the folder, such as the sources of its code.
/// `kepler build` ships them with a native player too.
///
/// # Errors
/// What is wrong with the project, or a file that it names but that must not leave the folder.
pub fn named(folder: &Path) -> Result<(Project, BTreeMap<String, Vec<u8>>), Failure> {
    let watched = Watched::default();
    let project = kepler_project::load_in(&watched, folder).map_err(|problems| {
        let lines: Vec<String> = problems.iter().map(ToString::to_string).collect();
        wrong(format!("{}: {}", folder.display(), lines.join("\n")))
    })?;
    presented(&watched, folder, &project).map_err(wrong)?;
    let mut files = BTreeMap::new();
    for path in watched.files.take() {
        let name = served(folder, &path).map_err(wrong)?;
        let bytes = Disk.read_whole(&path, MOST_BYTES);
        let bytes = bytes.map_err(|e| wrong(format!("{}: {e}", path.display())))?;
        files.insert(name, bytes);
    }
    for path in watched.folders.take() {
        let Ok(inside) = path.strip_prefix(folder) else {
            continue;
        };
        if inside.as_os_str().is_empty() {
            continue;
        }
        let name = served(folder, &path).map_err(wrong)?;
        if !files
            .keys()
            .any(|file| file.starts_with(&format!("{name}/")))
        {
            files.insert(format!("{name}/{EMPTY}"), vec![]);
        }
    }
    Ok((project, files))
}

/// Looks at what the player reads besides the documents: what `presentation` names, and the files
/// that those name in turn.
fn presented(files: &Watched, folder: &Path, project: &Project) -> Result<(), String> {
    let failed = |path: &Path, e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    // The loader looked at each model and marker file itself, but not at what a model names.
    let models = (project.figures.iter())
        .flat_map(|figure| iter::once(&figure.model).chain(figure.extra.iter().map(|e| &e.model)))
        .chain((project.marks.iter()).filter_map(|mark| match &mark.shows {
            Shows::Model { model, .. } => Some(model),
            // A screen names no file, and the loader looked at it.
            Shows::Screen(_) => None,
        }));
    for model in models {
        let path = folder.join(model);
        let bytes = files.read_whole(&path, MOST_BYTES);
        let bytes = bytes.map_err(|e| failed(&path, &e))?;
        let beside = path.parent().unwrap_or(folder);
        kepler_anim::Model::from_gltf(&bytes, |uri| {
            let path = beside.join(uri);
            files
                .read_whole(&path, MOST_BYTES)
                .map_err(|e| failed(&path, &e))
        })
        .map_err(|e| failed(&path, &e))?;
    }
    // The project's own sounds and those of its blocks. Only the names of the files:
    // `kepler-audio` reads and checks the rest.
    if let Some(sounds) = &project.sound_table {
        let table: toml::Table = toml::from_str(sounds).map_err(|e| format!("the sounds: {e}"))?;
        let sounds = table.get("sound").and_then(toml::Value::as_array);
        for sound in sounds.into_iter().flatten() {
            let Some(file) = sound.get("file").and_then(toml::Value::as_str) else {
                continue;
            };
            let path = folder.join(file);
            match files.read_whole(&path, MOST_BYTES) {
                // One that isn't there yet plays its placeholder.
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(failed(&path, &e)),
                _ => {}
            }
        }
    }
    if let Some(render) = &project.presentation.render {
        let stages = folder.join(render).with_file_name("stages");
        // As `apps/player/src/look.rs` reads them: not every project has stages of its own, a
        // link isn't followed, and a file beside the folders of the stages is none of theirs.
        let mut folders = vec![];
        if Disk.entry(&stages).ok() == Some(Entry::Folder) {
            folders.push(stages.clone());
        }
        while let Some(at) = folders.pop() {
            for (name, kind) in files.list(&at).map_err(|e| failed(&at, &e))? {
                let path = at.join(&name);
                if name.starts_with('.') {
                    continue;
                }
                match kind {
                    Entry::Folder => folders.push(path),
                    Entry::File if at != stages => drop(files.entry(&path)),
                    Entry::File | Entry::Link | Entry::Other => {}
                }
            }
        }
    }
    Ok(())
}

/// The name of the file or folder `path` in the project at `folder`, if a page may have it.
fn served(folder: &Path, path: &Path) -> Result<String, String> {
    let refused = |why: &str| {
        format!(
            "{}: {why}, so a web page can't get it, and can't play the project",
            path.display()
        )
    };
    let inside = (path.strip_prefix(folder)).map_err(|_| refused("is outside the project"))?;
    let mut at = folder.to_path_buf();
    let mut parts = vec![];
    for part in inside.components() {
        let Component::Normal(part) = part else {
            return Err(refused("is outside the project"));
        };
        let name = part.to_str().ok_or_else(|| refused("isn't UTF-8"))?;
        if name.starts_with('.') {
            return Err(refused("is hidden"));
        }
        at.push(part);
        if Disk.entry(&at).is_ok_and(|entry| entry == Entry::Link) {
            return Err(refused("is behind a symbolic link"));
        }
        parts.push(name);
    }
    Ok(parts.join("/"))
}

/// The list of `files` for the page, see [`LIST`].
pub fn list(files: &BTreeMap<String, Vec<u8>>) -> String {
    serde_json::to_string(&files.keys().collect::<Vec<_>>()).expect("names are JSON")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::Start as _;
    use std::fs;

    const BELL: &str = "name = \"bell\"\nversion = \"1.0.0\"\nabout = \"Rings.\"\nlicense = \"MIT\"\nadds = [\"sounds/c.wav\"]\n";

    /// A project with a block, sounds, a stage and a screen, and files that are nobody's business.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("kepler-web-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let temp = Self(root);
            let still = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/still");
            for file in ["entities/field.yaml", "input/actions.yaml"] {
                temp.write(file, &fs::read_to_string(still.join(file)).unwrap());
            }
            let text = fs::read_to_string(still.join("project.toml")).unwrap();
            let look = "\n[presentation]\nscreens = [\"ui/hud.json\"]\nsounds = \"sounds/all.toml\"\n\
                        render = \"render/post.toml\"\nmodels = [\"models\"]\ntextures = [\"textures\"]\n";
            let block = "\n[[blocks]]\nname = \"bell\"\npath = \"blocks/bell\"\n";
            temp.write("project.toml", &format!("{text}{look}{block}"));
            temp.write("blocks/bell/block.toml", BELL);
            temp.write(
                "blocks/bell/sounds.toml",
                "[[sound]]\ntag = \"C\"\nfile = \"sounds/c.wav\"\n",
            );
            temp.write("blocks/bell/sounds/c.wav", "RIFF");
            temp.write("blocks/bell/KB.md", "");
            temp.write("ui/hud.json", "{}");
            temp.write(
                "sounds/all.toml",
                "[[sound]]\ntag = \"A\"\nfile = \"a.wav\"\n[[sound]]\ntag = \"B\"\nfile = \"b.wav\"\n",
            );
            temp.write("sounds/a.wav", "RIFF");
            temp.write("render/post.toml", "");
            temp.write("render/stages/mine/stage.toml", "");
            temp.write("render/stages/.DS_Store", "");
            // The player reads only what is in the folder of a stage.
            temp.write("render/stages/notes.txt", "secret");
            temp.write("models/draft.blend", "");
            temp.write("textures/README.md", "");
            for secret in [
                ".env",
                ".kepler/hub.json",
                "secret.json",
                "entities/notes.txt",
            ] {
                temp.write(secret, "secret");
            }
            temp
        }

        fn write(&self, file: &str, text: &str) {
            let path = self.0.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_page_gets_the_files_that_the_project_names_and_no_other() {
        let project = Temp::new("names");
        let code = Folder::read(&project.0).map_err(|e| e.1).unwrap();
        let files = files(&project.0, &code).map_err(|e| e.1).unwrap();
        let want = [
            "blocks/bell/block.toml",
            "blocks/bell/sounds.toml",
            "blocks/bell/sounds/c.wav",
            "entities/field.yaml",
            "input/actions.yaml",
            // Nothing in these two is for the page, but the project names them.
            "models/.empty",
            "project.toml",
            "render/post.toml",
            "render/stages/mine/stage.toml",
            "sounds/a.wav",
            "sounds/all.toml",
            "textures/.empty",
            "ui/hud.json",
        ];
        assert_eq!(files.keys().collect::<Vec<_>>(), want);
        assert_eq!(files["sounds/a.wav"], b"RIFF");
        // The page loads the same project from them.
        let memory = kepler_content::Memory::new(files).unwrap();
        assert!(kepler_project::load_in(&memory, Path::new("")).is_ok());
    }

    /// The test figure as a `.gltf`, which names the file of its data, and that data.
    fn split(data: &str) -> (Vec<u8>, &'static [u8]) {
        let glb = kepler_anim::TEST_FIGURE;
        let size = |at: usize| u32::from_le_bytes(glb[at..at + 4].try_into().unwrap()) as usize;
        // After the 12 bytes of the head, each part has its size, its kind and its bytes.
        let (json, bin) = (size(12), size(20 + size(12)));
        let mut text: serde_json::Value = serde_json::from_slice(&glb[20..20 + json]).unwrap();
        text["buffers"][0]["uri"] = data.into();
        let bin = &glb[28 + json..28 + json + bin];
        (serde_json::to_vec(&text).unwrap(), bin)
    }

    /// A figure's clips from other files, its marker files and what the marks show are there too, with the files that
    /// such a clip's model names.
    #[test]
    fn a_page_gets_the_extra_clips_and_the_markers_of_a_figure() {
        let project = Temp::new("figures");
        let manifest = project.0.join("project.toml");
        let text = fs::read_to_string(&manifest).unwrap().replace(
            "[presentation]\n",
            "[presentation]\nfigures = \"figures.toml\"\n",
        );
        fs::write(&manifest, text).unwrap();
        project.write(
            "figures.toml",
            "[[figure]]\ncontroller = \"Thing\"\nmodel = \"models/a.glb\"\n\
                 markers = \"models/a.json\"\n\
                 [[figure.extra]]\nclip = \"go\"\nmodel = \"models/b.gltf\"\n\
                 markers = \"models/b.json\"\n\
                 [[mark]]\ncontroller = \"Thing\"\nmodel = \"models/c.gltf\"\n\
                 [[mark]]\ncontroller = \"Thing\"\nscreen = \"ui/over.json\"\n",
        );
        project.write("ui/over.json", "{}");
        for file in ["a.glb", "unused.glb"] {
            fs::write(
                project.0.join("models").join(file),
                kepler_anim::TEST_FIGURE,
            )
            .unwrap();
        }
        let (gltf, data) = split("b.bin");
        fs::write(project.0.join("models/b.gltf"), gltf).unwrap();
        fs::write(project.0.join("models/b.bin"), data).unwrap();
        let (gltf, data) = split("c.bin");
        fs::write(project.0.join("models/c.gltf"), gltf).unwrap();
        fs::write(project.0.join("models/c.bin"), data).unwrap();
        project.write("models/a.json", "{}");
        project.write("models/b.json", "{}");
        let code = Folder::read(&project.0).map_err(|e| e.1).unwrap();
        let files = files(&project.0, &code).map_err(|e| e.1).unwrap();
        let models: Vec<_> = files.keys().filter(|f| f.starts_with("models/")).collect();
        let want = [
            "models/a.glb",
            "models/a.json",
            "models/b.bin",
            "models/b.gltf",
            "models/b.json",
            "models/c.bin",
            "models/c.gltf",
        ];
        assert_eq!(models, want);
        assert!(files.contains_key("ui/over.json"));
    }

    /// The player ignores it too.
    #[cfg(unix)]
    #[test]
    fn a_stages_folder_that_is_a_link_gives_nothing() {
        let project = Temp::new("linked");
        let stages = project.0.join("render/stages");
        fs::rename(&stages, project.0.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(project.0.join("elsewhere"), &stages).unwrap();
        let code = Folder::read(&project.0).map_err(|e| e.1).unwrap();
        let files = files(&project.0, &code).map_err(|e| e.1).unwrap();
        assert!(
            files.keys().all(|name| !name.contains("stage")),
            "{files:?}"
        );
    }

    #[test]
    fn a_hidden_file_or_one_outside_is_refused() {
        let project = Temp::new("hidden");
        let code = Folder::read(&project.0).map_err(|e| e.1).unwrap();
        let sounds = |file: &str| {
            project.write(
                "sounds/all.toml",
                &format!("[[sound]]\ntag = \"A\"\nfile = \"{file}\"\n"),
            );
            // Code that no block needs, for a project that may not read.
            files(&project.0, &code).err().unwrap().1
        };
        let said = sounds("../.env");
        assert!(said.contains("must be a path beside the table"), "{said}");
        project.write("sounds/.a.wav", "");
        let said = sounds(".a.wav");
        assert!(said.contains("hidden"), "{said}");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(project.0.join(".kepler"), project.0.join("sounds/more"))
                .unwrap();
            let said = sounds("more/hub.json");
            assert!(said.contains("symbolic link"), "{said}");
            // The player would play it, so the page can't just go without.
            std::os::unix::fs::symlink(project.0.join(".env"), project.0.join("sounds/b.wav"))
                .unwrap();
            let said = sounds("b.wav");
            assert!(said.contains("symbolic link"), "{said}");
        }
    }
}
