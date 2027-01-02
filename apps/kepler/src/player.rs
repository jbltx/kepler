//! `kepler hub player`: plays the game of a project for the hub.
//!
//! The hub is a library that knows no game. This program runs any project through the runtime
//! (decision 0012), so the hub starts it a second time for the playtests. It reads the project's
//! structure and the code of its blocks from the folder, and the documents from the hub: those are
//! what a playtest changes, also in a workspace.

use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, OnceLock},
    time::Duration,
};

use kepler_content::{Disk, Entry, Files, Format, Kind, Memory, Value as Node, check};
use kepler_hub::{Game, Load, Playtests, World, serve_playtests};
use kepler_project::PROJECT_FILE;
use kepler_protocol::{InputValue, Path as Document, Pattern, Seed, StateHash};
use kepler_replay::Game as _;
use kepler_runtime::{Actions, MAX_PLAYERS};
use kepler_ugas::{AttributeId, TagId};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::games::Start;
use crate::project::{Folder, Run, is_project};

/// Where a project has its playtests.
const SCRIPTS: &str = "playtests/**";
/// The most seconds of one playtest.
const LONGEST: Duration = Duration::from_secs(30);

/// The folders of `project.toml` that hold the documents of the game.
#[derive(Deserialize)]
struct Folders {
    #[serde(default)]
    documents: Vec<String>,
    #[serde(default)]
    input: Vec<String>,
}

impl Folders {
    fn read(project: &Path) -> Result<Self, String> {
        let file = project.join(PROJECT_FILE);
        let text = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))
    }

    /// Each as the hub names a document, without `./` and a last `/`.
    fn names(&self) -> Vec<String> {
        let all = self.documents.iter().chain(&self.input);
        let name = |folder: &String| {
            let folder = folder.trim_end_matches('/');
            folder.strip_prefix("./").unwrap_or(folder).to_owned()
        };
        all.map(name).collect()
    }

    /// The documents that the hub gives: of one folder, or of the whole project.
    fn pattern(&self) -> Result<Pattern, String> {
        let text = match &self.names()[..] {
            [one] if !one.is_empty() && one != "." => format!("{one}/**"),
            _ => "**".into(),
        };
        Pattern::parse(&text).map_err(|e| e.to_string())
    }
}

/// How `kepler hub serve` plays the game of the project in `folder`. `None` for a folder that is no
/// project: its hub has no playtests.
pub fn playtests(folder: &Path) -> Result<Option<Playtests>, String> {
    if !is_project(folder) {
        return Ok(None);
    }
    let folders = Folders::read(folder)?;
    let project = kepler_project::load(folder).map_err(|problems| {
        let lines: Vec<String> = problems.iter().map(ToString::to_string).collect();
        format!("{}: {}", folder.display(), lines.join("\n"))
    })?;
    // A script doesn't name a scene. The runtime spawns all of them, and the first names the game.
    let scene = project.game.scenes.first().map(|scene| scene.name.clone());
    let scene = scene.ok_or_else(|| format!("{}: the project has no scene", folder.display()))?;
    let folder = folder.canonicalize().map_err(|e| e.to_string())?;
    Ok(Some(Playtests {
        documents: folders.pattern()?,
        scripts: Pattern::parse(SCRIPTS).map_err(|e| e.to_string())?,
        scene,
        program: Arc::new(move || {
            let mut command = Command::new(env::current_exe()?);
            command.args(["hub", "player", "--project"]).arg(&folder);
            Ok(command)
        }),
        scenes: Arc::new(scenes_in),
        longest: LONGEST,
    }))
}

/// The valid scenes in a document, by their names.
fn scenes_in(name: &str, text: &str) -> Vec<String> {
    let Some(format) = Format::of(name) else {
        return vec![];
    };
    let report = check(name, text, format);
    let scenes = report
        .documents
        .iter()
        .filter(|doc| doc.kind == Kind::Scene);
    scenes
        .filter_map(|doc| doc.name().map(Into::into))
        .collect()
}

pub fn run(folder: &Path) -> io::Result<()> {
    serve_playtests(&Loader {
        folder: folder.to_owned(),
        read: OnceLock::new(),
    })
}

/// The project's folder, with the hub's documents in place of those on the disk.
struct Overlay<'a> {
    folder: &'a Path,
    /// What the hub gives. A document on the disk that matches but isn't in `documents` is gone.
    pattern: &'a Pattern,
    documents: Memory,
}

impl Overlay<'_> {
    fn inside<'p>(&self, path: &'p Path) -> io::Result<&'p Path> {
        path.strip_prefix(self.folder).map_err(io::Error::other)
    }

    /// Whether only the hub says what is in the file with this name. A name that the hub can't
    /// have stays as it is on the disk.
    fn is_hubs(&self, inside: &Path) -> bool {
        let names: Option<Vec<_>> = inside.iter().map(|name| name.to_str()).collect();
        let Some(name) = names.map(|names| names.join("/")) else {
            return false;
        };
        let document = Document::parse(&name);
        Format::of(&name).is_some() && document.is_ok_and(|path| self.pattern.matches(&path))
    }
}

impl Files for Overlay<'_> {
    fn entry(&self, path: &Path) -> io::Result<Entry> {
        let inside = self.inside(path)?;
        match Disk.entry(path) {
            Ok(Entry::File) if self.is_hubs(inside) => self.documents.entry(inside),
            // It may be new in the workspace.
            Err(e) if e.kind() == io::ErrorKind::NotFound => self.documents.entry(inside),
            found => found,
        }
    }

    fn read(&self, path: &Path, limit: u64) -> io::Result<Vec<u8>> {
        let inside = self.inside(path)?;
        if self.is_hubs(inside) {
            self.documents.read(inside, limit)
        } else {
            Disk.read(path, limit)
        }
    }

    fn list(&self, path: &Path) -> io::Result<Vec<(String, Entry)>> {
        let inside = self.inside(path)?;
        let hubs = self.documents.list(inside);
        let mut all: BTreeMap<String, Entry> = match Disk.list(path) {
            Ok(found) => found.into_iter().collect(),
            Err(e) if e.kind() == io::ErrorKind::NotFound && hubs.is_ok() => BTreeMap::new(),
            Err(e) => return Err(e),
        };
        all.retain(|name, entry| *entry != Entry::File || !self.is_hubs(&inside.join(name)));
        for (name, entry) in hubs.unwrap_or_default() {
            all.entry(name).or_insert(entry);
        }
        Ok(all.into_iter().collect())
    }
}

struct Loader {
    folder: PathBuf,
    /// Which documents the hub gives, the project and the code of its blocks, read at the first playtest: the code may cook.
    read: OnceLock<Result<(Pattern, Folder), String>>,
}

/// A project with the hub's documents. To load them is the slow part. A game at tick 0 follows from
/// this and a seed.
struct Loaded {
    folder: Arc<Folder>,
    names: Arc<Names>,
}

/// What a script can name, so that a typo in a script doesn't look like a result.
struct Names {
    actions: BTreeSet<String>,
    /// With those that hold others, such as `State` for `State.Dead`.
    tags: BTreeSet<String>,
}

impl Load for Loader {
    type World = Loaded;

    fn load(
        &self,
        scene: &str,
        documents: &BTreeMap<String, String>,
    ) -> Result<Loaded, Vec<String>> {
        let read = self.read.get_or_init(|| {
            let pattern = Folders::read(&self.folder)?.pattern()?;
            let folder = Folder::read(&self.folder).map_err(|failure| failure.1)?;
            Ok((pattern, folder))
        });
        let (pattern, folder) = read.as_ref().map_err(|why| vec![why.clone()])?;
        let bytes = |(name, text): (&String, &String)| (name.clone(), text.clone().into_bytes());
        let files = Overlay {
            folder: &self.folder,
            pattern,
            documents: Memory::new(documents.iter().map(bytes).collect())
                .map_err(|e| vec![e.to_string()])?,
        };
        // All the checks of a normal load, so that what plays here also loads once it's merged.
        let project = kepler_project::load_in(&files, &self.folder)
            .map_err(|all| all.iter().map(ToString::to_string).collect::<Vec<_>>())?;
        let game = &project.game;
        let mut names = Names {
            actions: BTreeSet::new(),
            tags: BTreeSet::new(),
        };
        for document in &game.documents {
            match document.kind {
                Kind::InputAction => names.actions.extend(document.name().map(Into::into)),
                Kind::GameplayTag => texts(&document.value, "tag", &mut names.tags),
                _ => {}
            }
        }
        for tag in names.tags.clone() {
            let ends = tag.match_indices('.').map(|(end, _)| tag[..end].to_owned());
            names.tags.extend(ends);
        }
        if !game.scenes.iter().any(|s| s.name == scene) {
            let had: Vec<_> = game
                .scenes
                .iter()
                .map(|s| format!("`{}`", s.name))
                .collect();
            return Err(vec![format!(
                "there is no scene `{scene}`. The game has {}",
                had.join(", ")
            )]);
        }
        let folder = folder.with_project(project);
        // Whatever can't start fails here, and not in each playtest.
        folder.start(0).map_err(|failure| vec![failure.1])?;
        Ok(Loaded {
            folder: Arc::new(folder),
            names: Arc::new(names),
        })
    }
}

/// Collects each text with this key.
fn texts(value: &Node, key: &str, found: &mut BTreeSet<String>) {
    for item in value.as_list().unwrap_or_default() {
        texts(item, key, found);
    }
    for (name, value) in value.as_map().iter().flat_map(|map| map.iter()) {
        match value.as_text() {
            Some(text) if name == key => {
                found.insert(text.into());
            }
            _ => texts(value, key, found),
        }
    }
}

impl World for Loaded {
    type Game = Running;

    fn start(&self, seed: Seed) -> Running {
        Running {
            run: self.folder.start(seed.0).map_err(|failure| failure.1),
            held: BTreeMap::new(),
            names: Arc::clone(&self.names),
            folder: Arc::clone(&self.folder),
        }
    }
}

struct Running {
    /// It started when the documents loaded, so only a seed could make it fail here.
    run: Result<Run, String>,
    /// What each player holds. An action keeps its value until a step sets it again, as a key
    /// stays down, so each tick sends it.
    held: BTreeMap<u32, BTreeMap<String, f64>>,
    names: Arc<Names>,
    folder: Arc<Folder>,
}

impl Running {
    fn run(&self) -> Result<&Run, String> {
        self.run.as_ref().map_err(Clone::clone)
    }

    /// The instances of the placements, in their order.
    fn instances(&self) -> impl Iterator<Item = &str> {
        let scenes = self.folder.project().game.scenes.iter();
        let placements = scenes.flat_map(|scene| &scene.placements);
        placements.filter_map(|placement| placement.instance.as_deref())
    }

    fn view(&self, instance: &str) -> Option<kepler_ugas::View<'_>> {
        let run = self.run.as_ref().ok()?;
        let entity = run.runtime().entity(instance)?;
        kepler_ugas::view(run.world(), entity)
    }
}

impl Game for Running {
    fn set(&mut self, player: u32, input: &str, value: &InputValue) -> Result<(), String> {
        if player >= MAX_PLAYERS {
            return Err(format!(
                "player {player} is too many: at most {MAX_PLAYERS} play"
            ));
        }
        if !self.names.actions.contains(input) {
            return Err(format!("the project has no InputAction named `{input}`"));
        }
        let InputValue::One(value) = value else {
            return Err(format!("the action `{input}` takes one number"));
        };
        let held = self.held.entry(player).or_default();
        held.insert(input.to_owned(), *value);
        Ok(())
    }

    fn tick(&mut self) -> Result<(), String> {
        let run = self.run.as_mut().map_err(|why| why.clone())?;
        for (player, values) in &self.held {
            let input = Actions {
                player: *player,
                values: values.clone(),
            };
            run.input(&input.into()).map_err(|e| e.to_string())?;
        }
        let failed = run.failures().len();
        run.tick().map_err(|e| e.to_string())?;
        match run.failures().get(failed) {
            Some(failure) => Err(failure.clone()),
            None => Ok(()),
        }
    }

    fn hash(&self) -> Result<StateHash, String> {
        let hash = self.run()?.world().hash();
        hash.map(StateHash).map_err(|e| e.to_string())
    }

    fn observe(&self) -> Value {
        let mut all = Map::new();
        for instance in self.instances() {
            let Some(view) = self.view(instance) else {
                continue;
            };
            let attributes = view.attributes().map(|attribute| {
                let value = view.current(AttributeId::of(attribute));
                // JSON has no infinity.
                let value = match value {
                    Some(value) if value.is_finite() => json!(value),
                    Some(value) => json!(value.to_string()),
                    None => Value::Null,
                };
                (attribute.to_owned(), value)
            });
            let mut seen = Map::new();
            seen.insert("attributes".into(), Value::Object(attributes.collect()));
            let holds = |tag: &&String| view.tag_count(TagId::of(tag)) > 0;
            let tags: Vec<_> = self.names.tags.iter().filter(holds).collect();
            seen.insert("tags".into(), json!(tags));
            all.insert(instance.to_owned(), Value::Object(seen));
        }
        Value::Object(all)
    }

    fn has(&self, instance: &str) -> bool {
        self.run
            .as_ref()
            .is_ok_and(|run| run.runtime().entity(instance).is_some())
    }

    fn attribute(&self, instance: &str, name: &str) -> Option<f64> {
        let view = self.view(instance)?;
        if !view.attributes().any(|attribute| attribute == name) {
            return None;
        }
        view.current(AttributeId::of(name))
    }

    fn tag(&self, instance: &str, tag: &str) -> Option<bool> {
        if !self.names.tags.contains(tag) {
            return None;
        }
        // As UGAS matches tags: who holds `State.Dead` holds `State`.
        Some(self.view(instance)?.all_tag_count(TagId::of(tag)) > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scene_is_a_valid_document_of_that_kind() {
        let two =
            "kind: Scene\nname: A\nplacements: []\n---\nkind: Scene\nname: B\nplacements: []\n";
        assert_eq!(scenes_in("a.yaml", two), ["A", "B"]);
        assert!(scenes_in("a.yaml", "kind: Curve\nname: c\n").is_empty());
        assert!(scenes_in("README.md", "kind: Scene").is_empty());
    }

    #[test]
    fn the_hub_gives_the_documents_of_the_projects_folders() {
        let folders = |documents: &[&str], input: &[&str]| Folders {
            documents: documents.iter().map(|&f| f.into()).collect(),
            input: input.iter().map(|&f| f.into()).collect(),
        };
        let one = folders(&["./entities/"], &[]);
        assert_eq!(one.pattern().unwrap().as_str(), "entities/**");
        let two = folders(&["entities"], &["input"]);
        assert_eq!(two.pattern().unwrap().as_str(), "**");
    }

    #[test]
    fn the_hubs_documents_replace_those_of_the_folder() {
        let root = env::temp_dir().join(format!("kepler-overlay-{}", std::process::id()));
        fs::create_dir_all(root.join("entities/old")).unwrap();
        for file in ["a.yaml", "gone.yaml", "notes.txt", "old/b.json"] {
            fs::write(root.join("entities").join(file), "disk").unwrap();
        }
        fs::write(root.join("other.yaml"), "disk").unwrap();
        let documents = ["entities/a.yaml", "entities/new/c.yaml"];
        let files = Overlay {
            folder: &root,
            pattern: &Pattern::parse("entities/**").unwrap(),
            documents: Memory::new(documents.map(|n| (n.into(), b"hub".to_vec())).into()).unwrap(),
        };
        let entry = |name: &str| files.entry(&root.join(name)).ok();
        let list = |name: &str| files.list(&root.join(name)).unwrap();
        let text = |name: &str| files.read(&root.join(name), 9).ok();
        let (file, folder) = (Entry::File, Entry::Folder);
        let entities = [
            ("a.yaml", file),
            ("new", folder),
            ("notes.txt", file),
            ("old", folder),
        ];
        assert_eq!(list("entities"), entities.map(|(n, e)| (n.to_owned(), e)));
        assert_eq!(list("entities/new"), [("c.yaml".to_owned(), file)]);
        assert_eq!(list("entities/old"), []);
        assert!(files.list(&root.join("nowhere")).is_err());
        assert_eq!(entry("entities/a.yaml"), Some(file));
        assert_eq!(entry("entities/new"), Some(folder));
        assert_eq!(entry("entities/new/c.yaml"), Some(file));
        assert_eq!(entry("entities/gone.yaml"), None);
        assert_eq!(text("entities/a.yaml").as_deref(), Some(&b"hub"[..]));
        assert_eq!(text("entities/gone.yaml"), None);
        // The hub doesn't give these.
        assert_eq!(text("entities/notes.txt").as_deref(), Some(&b"disk"[..]));
        assert_eq!(text("other.yaml").as_deref(), Some(&b"disk"[..]));
        fs::remove_dir_all(&root).unwrap();
    }
}
