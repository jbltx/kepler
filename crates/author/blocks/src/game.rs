//! The files of a game that blocks touch.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    fs::OpenOptions,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use kepler_content::{Format, Load, MAX_TEXT, Report, check, load};
use sha2::{Digest, Sha256};

use crate::folder::{self, Kind};
use crate::manifest::{is_allowed, is_binary};
use crate::project::{self, ORIGINS, PROJECT};
use crate::{Block, MAX_FILE, Plan, Refused};

/// Where the documents of a game are.
pub(crate) const DOCUMENTS: &str = "entities";
/// Where a game keeps each block as it came, to compare with later. Nothing plays these files.
pub(crate) const KEPT: &str = "blocks";
/// Those of [`KINDS`](crate::KINDS), so that a block never replaces a file there, and that of the
/// copies.
const FOLDERS: [&str; 11] = [
    DOCUMENTS,
    "playtests",
    "systems",
    "models",
    "textures",
    "sounds",
    "shaders",
    "render",
    "ui",
    "input",
    KEPT,
];

/// The most files and folders in each of these folders.
const MOST: usize = 100_000;

/// A game as it is before a block changes it.
#[derive(Clone, Debug, Default)]
pub struct Game {
    /// By the path in the game. Only texts that a block could change or that say something about it.
    pub(crate) files: BTreeMap<String, String>,
    /// Those of all files, also of links and images.
    pub(crate) names: Names,
    /// Of each file of [`BINARY`](crate::BINARY): its SHA-256, or `None` if it has more bytes than a
    /// file of a block can have. An update compares them, and nobody needs more of a large model.
    pub(crate) hashes: BTreeMap<String, Option<String>>,
    /// The bytes of those in `blocks/`, the copies, which an update reads as the block that came.
    pub(crate) bytes: BTreeMap<String, Vec<u8>>,
    /// How the hub of the game writes a document, if it is in one. See [`through_hub`](Self::through_hub).
    pub(crate) form: Option<Form>,
}

/// The text that a hub writes for the text of a document, by its path. `None` if it can't read it.
pub type Form = fn(&str, &str) -> Option<String>;

impl Game {
    /// A game in memory, by the paths of its files.
    #[must_use]
    pub fn new(files: BTreeMap<String, String>) -> Self {
        let mut names = Names::default();
        for name in files.keys() {
            // Two that are already there aren't the fault of a block.
            let _ = names.add(name);
        }
        Self {
            files,
            names,
            form: None,
            ..Self::default()
        }
    }

    /// The same with the files of [`BINARY`](crate::BINARY) apart, as bytes.
    #[must_use]
    pub fn with_bytes(files: BTreeMap<String, String>, bytes: BTreeMap<String, Vec<u8>>) -> Self {
        let mut game = Self::new(files);
        for (name, bytes) in bytes {
            let _ = game.names.add(&name);
            game.hashes.insert(name.clone(), Some(hash(&bytes)));
            game.bytes.insert(name, bytes);
        }
        game
    }

    /// A game that changes only through a hub, by its documents as `form` writes them.
    ///
    /// A hub writes data in its own way, so the documents of a block come in that form, and an
    /// update compares them so. It writes only data and text files, so the copy of a block keeps
    /// the others in `origin.json`.
    #[must_use]
    pub fn through_hub(files: BTreeMap<String, String>, form: Form) -> Self {
        Self {
            form: Some(form),
            ..Self::new(files)
        }
    }

    /// A block with its documents as the hub of this game writes them.
    pub(crate) fn formed(&self, block: &Block) -> Result<Block, Refused> {
        let Some(form) = self.form else {
            return Ok(block.clone());
        };
        if let Some(name) = block.bytes.keys().next() {
            return Err(Refused::one(format!(
                "{name}: the hub can't hold such a file yet. Use `kepler block` in the game's folder"
            )));
        }
        let mut files = block.files.clone();
        let mut problems = vec![];
        for (name, text) in block.added() {
            // A hub holds documents and playtests. Other files, such as screens, it keeps as text.
            let is_held = name.starts_with("entities/") || name.starts_with("playtests/");
            if !is_held || Format::of(name).is_none() {
                continue;
            }
            match form(name, text) {
                Some(formed) => drop(files.insert(name.into(), formed)),
                None => problems.push(format!("{name}: the hub can't read it")),
            }
        }
        Refused::unless(problems, ())?;
        Block::from_parts(files, block.bytes.clone())
    }

    /// Reads the game in a folder. There can be none yet.
    ///
    /// # Errors
    /// If a file can't be read, or `entities/`, `playtests/` or `blocks/` is a link.
    pub fn read(root: &Path) -> Result<Self, Refused> {
        let mut game = Self::default();
        for entry in fs::read_dir(root).map_err(|e| Refused::one(e.to_string()))? {
            let name = entry.map_err(|e| Refused::one(e.to_string()))?.file_name();
            let name = name.to_string_lossy();
            let same = FOLDERS.iter().find(|f| f.eq_ignore_ascii_case(&name));
            if let Some(folder) = same.filter(|folder| **folder != name) {
                let why = format!("{name:?} has to be `{folder}`, with small letters");
                return Err(Refused::one(why));
            }
        }
        for folder in FOLDERS {
            match folder::kind(&root.join(folder)).map_err(Refused::one)? {
                None => continue,
                Some(Kind::Folder) => {}
                Some(_) => return Err(Refused::one(format!("`{folder}` isn't a folder"))),
            }
            for (name, kind) in folder::list(root, folder, MOST).map_err(Refused::one)? {
                if kind == Kind::Folder {
                    let _ = game.names.add_folder(&name);
                    continue;
                }
                let _ = game.names.add(&name);
                let is_blocks = folder == KEPT || is_allowed(&name);
                if kind == Kind::File && is_binary(&name) && is_blocks {
                    game.read_binary(root, &name, folder == KEPT)?;
                    continue;
                }
                // An update merges the texts that a block can bring. Others, such as a picture of
                // another kind, only have to stay where they are.
                let is_text = folder == KEPT || Format::of(&name).is_some() || is_allowed(&name);
                if kind == Kind::File && is_text {
                    let text = folder::read(root, &name, MAX_TEXT).map_err(Refused::one)?;
                    game.files.insert(name, text);
                }
            }
        }
        game.read_project(root)?;
        Ok(game)
    }

    /// `project.toml`, and the documents of the folders that it names outside of [`FOLDERS`].
    fn read_project(&mut self, root: &Path) -> Result<(), Refused> {
        match folder::kind(&root.join(PROJECT)).map_err(Refused::one)? {
            Some(Kind::File) => {}
            None => return Ok(()),
            Some(_) => return Err(Refused::one(format!("`{PROJECT}` isn't a file"))),
        }
        let text = folder::read(root, PROJECT, MAX_TEXT).map_err(Refused::one)?;
        let _ = self.names.add(PROJECT);
        let others = project::folders(&text).into_iter().filter(|name| {
            let top = name.split('/').next().unwrap_or_default();
            // Only a plain path in the project. Its loader says what is wrong with another one.
            !FOLDERS.contains(&top) && kepler_protocol::Path::parse(name).is_ok()
        });
        self.files.insert(PROJECT.into(), text);
        for start in others.collect::<Vec<_>>() {
            if folder::kind(&root.join(&start)).map_err(Refused::one)? != Some(Kind::Folder) {
                continue;
            }
            for (name, kind) in folder::list(root, &start, MOST).map_err(Refused::one)? {
                if kind == Kind::Folder {
                    let _ = self.names.add_folder(&name);
                    continue;
                }
                let _ = self.names.add(&name);
                if kind == Kind::File && Format::of(&name).is_some() {
                    let text = folder::read(root, &name, MAX_TEXT).map_err(Refused::one)?;
                    self.files.insert(name, text);
                }
            }
        }
        Ok(())
    }

    /// Whether it is a project, with a `project.toml`. Then each block is in `blocks/<name>/`.
    pub(crate) fn is_project(&self) -> bool {
        self.files.contains_key(PROJECT)
    }

    /// Where it keeps each block as it came.
    pub(crate) fn origins(&self) -> &'static str {
        if self.is_project() { ORIGINS } else { KEPT }
    }

    /// Takes the hash of a file of bytes, and the bytes of one in a copy.
    fn read_binary(&mut self, root: &Path, name: &str, keeps: bool) -> Result<(), Refused> {
        let size = fs::symlink_metadata(root.join(name)).map_err(|e| Refused::one(e.to_string()));
        if !keeps && size?.len() > MAX_FILE as u64 {
            self.hashes.insert(name.into(), None);
            return Ok(());
        }
        let bytes = folder::read_bytes(root, name, MAX_FILE).map_err(Refused::one)?;
        self.hashes.insert(name.into(), Some(hash(&bytes)));
        if keeps {
            self.bytes.insert(name.into(), bytes);
        }
        Ok(())
    }

    /// Writes what a plan for this game says, all or nothing. `self` is the game that the plan was
    /// made for, as [`read`](Self::read) gave it.
    ///
    /// # Errors
    /// If the game isn't as it was when it was read, also in a file that the plan doesn't change, or
    /// the disk fails. Then it takes back what it already wrote. It leaves alone what somebody else
    /// wrote in the meantime, and says so. Nothing takes it back if the process dies halfway.
    pub fn write(&self, root: &Path, plan: &Plan) -> Result<(), Refused> {
        self.write_with(root, plan, |_| {})
    }

    /// `before_each` runs before each file, so that a test can be somebody else.
    fn write_with(
        &self,
        root: &Path,
        plan: &Plan,
        mut before_each: impl FnMut(&str),
    ) -> Result<(), Refused> {
        Refused::unless(self.changes(Self::read(root)?, plan), ())?;
        // The old bytes of what it replaces, to take it back. The game kept only their hashes.
        let mut old_bytes = BTreeMap::new();
        for name in plan.bytes.keys() {
            let Some(was) = self.hashes.get(name) else {
                continue;
            };
            let now = folder::read_bytes(root, name, MAX_FILE).ok();
            match now.filter(|now| Some(hash(now)) == *was) {
                Some(now) => drop(old_bytes.insert(name.as_str(), now)),
                None => return Err(Refused::one(format!("{name}: {CHANGED}"))),
            }
        }
        let texts = plan.texts.iter().map(|(name, text)| {
            let old = self.files.get(name).map(String::as_bytes);
            (name.as_str(), old, text.as_deref().map(str::as_bytes))
        });
        let bytes = plan.bytes.iter().map(|(name, new)| {
            let old = old_bytes.get(name.as_str()).map(Vec::as_slice);
            (name.as_str(), old, new.as_deref())
        });
        let mut folders = vec![];
        let mut done = vec![];
        // First what goes away: a new file can have its name in other letters.
        let (gone, new): (Vec<_>, Vec<_>) = texts.chain(bytes).partition(|(.., new)| new.is_none());
        for (name, old, text) in gone.into_iter().chain(new) {
            before_each(name);
            let ready = match text {
                Some(_) => make_folders(root, name, &mut folders),
                None => Ok(()),
            };
            let written = ready.and_then(|()| put(root, name, old, text));
            let Err(why) = written else {
                done.push((name, old, text));
                continue;
            };
            let mut problems = vec![format!("{name}: {why}")];
            for (name, old, text) in done.into_iter().rev() {
                if let Err(why) = put(root, name, text, old) {
                    problems.push(format!("{name}: can't undo the change: {why}"));
                }
            }
            for folder in folders.into_iter().rev() {
                // This fails if somebody else has put something there, and then it has to stay.
                let _ = fs::remove_dir(folder);
            }
            return Err(Refused(problems));
        }
        let gone = plan
            .texts
            .iter()
            .filter(|(_, text)| text.is_none())
            .map(|(name, _)| name);
        let gone = gone.chain(
            plan.bytes
                .iter()
                .filter(|(_, b)| b.is_none())
                .map(|(name, _)| name),
        );
        for name in gone {
            // Folders that are empty now, but not `entities` itself.
            let mut folder = name.as_str();
            while let Some((above, _)) = folder.rsplit_once('/')
                && above.contains('/')
                && fs::remove_dir(root.join(above)).is_ok()
            {
                folder = above;
            }
        }
        Ok(())
    }

    /// Why a plan for this game doesn't fit the game that is there now.
    fn changes(&self, mut now: Self, plan: &Plan) -> Vec<String> {
        // All texts, because a plan depends on more documents than it changes.
        let all: BTreeSet<_> = self.files.keys().chain(now.files.keys()).collect();
        let changed = all.into_iter();
        let changed = changed.filter(|name| self.files.get(*name) != now.files.get(*name));
        let mut problems: Vec<_> = changed.map(|name| format!("{name}: {CHANGED}")).collect();
        // Of the files of bytes only those that it writes: no document depends on another one.
        let changed = plan.bytes.keys();
        let changed = changed.filter(|name| self.hashes.get(*name) != now.hashes.get(*name));
        problems.extend(changed.map(|name| format!("{name}: {CHANGED}")));
        let texts = plan.texts.iter().map(|(name, text)| (name, text.is_none()));
        let files = texts.chain(
            plan.bytes
                .iter()
                .map(|(name, bytes)| (name, bytes.is_none())),
        );
        let (gone, new): (Vec<_>, Vec<_>) = files.partition(|(_, gone)| *gone);
        for (name, _) in gone {
            now.names.remove(name);
        }
        // Links and other files have no text here, but they can be in the way.
        for (name, _) in new {
            let has = |game: &Self| game.files.contains_key(name) || game.hashes.contains_key(name);
            if !has(self)
                && !has(&now)
                && let Err(why) = now.names.add(name)
            {
                problems.push(why);
            }
        }
        problems
    }

    /// The documents of the game, as `kepler-content` sees them.
    pub(crate) fn reports(&self) -> Vec<Report> {
        let folders = match self.files.get(PROJECT) {
            Some(text) => project::folders(text),
            None => vec![DOCUMENTS.to_owned()],
        };
        let below: Vec<_> = folders.iter().map(|folder| format!("{folder}/")).collect();
        let files = self
            .files
            .iter()
            .filter(|(name, _)| below.iter().any(|below| name.starts_with(below.as_str())));
        files
            .filter_map(|(name, text)| Some(check(name, text, Format::of(name)?)))
            .collect()
    }

    /// Why [`read`](Self::read) would refuse this game, apart from the size of its texts.
    pub(crate) fn too_many(&self) -> Vec<String> {
        let folders = FOLDERS.iter().filter(|folder| {
            let below = format!("{folder}/");
            let names = self.names.0.keys();
            names.filter(|name| name.starts_with(&below)).count() > MOST
        });
        folders
            .map(|folder| format!("`{folder}` would have more than {MOST} files and folders"))
            .collect()
    }

    pub(crate) fn load(&self) -> Load {
        load(self.reports())
    }
}

const CHANGED: &str = "somebody changed it in the meantime. Try again";

/// Makes the folders of a file, never through a link. Adds those that weren't there to `made`.
fn make_folders(root: &Path, name: &str, made: &mut Vec<PathBuf>) -> Result<(), String> {
    for (end, _) in name.match_indices('/') {
        let folder = &name[..end];
        let path = root.join(folder);
        match folder::kind(&path)? {
            Some(Kind::Folder) => {}
            Some(_) => return Err(format!("`{folder}` isn't a folder")),
            None => {
                fs::create_dir(&path).map_err(|e| e.to_string())?;
                made.push(path);
            }
        }
    }
    Ok(())
}

/// Changes a file from one text to another. `None` is no file. If it isn't as in `old`, somebody else
/// was there, and it stays as it is.
fn put(root: &Path, name: &str, old: Option<&[u8]>, new: Option<&[u8]>) -> Result<(), String> {
    match (old, new) {
        (Some(old), Some(new)) => replace(root, name, old, new),
        (None, Some(new)) => create(&root.join(name), new),
        (Some(old), None) => remove(root, name, old),
        (None, None) => Ok(()),
    }
}

/// Makes a new file with this text, or none. It never touches one that is there.
fn create(path: &Path, text: &[u8]) -> Result<(), String> {
    let file = OpenOptions::new().write(true).create_new(true).open(path);
    let mut file = file.map_err(|e| match e.kind() {
        ErrorKind::AlreadyExists => format!("{} is already there", path.display()),
        _ => e.to_string(),
    })?;
    let written = file.write_all(text);
    // Closed before it goes away, as some systems want it.
    let _ = { file };
    written.map_err(|e| {
        // From here on it is ours, and only a part of it is there.
        let _ = fs::remove_file(path);
        e.to_string()
    })
}

/// Puts another text into a file that has the text `old`, or leaves it as it is.
fn replace(root: &Path, name: &str, old: &[u8], text: &[u8]) -> Result<(), String> {
    // No document ends like this, so nothing reads it.
    let next = root.join(format!("{name}.new"));
    create(&next, text)?;
    // As late as possible. No system can compare and rename in one step.
    let renamed = has(root, name, old)
        .and_then(|()| fs::rename(&next, root.join(name)).map_err(|e| e.to_string()));
    renamed.inspect_err(|_| {
        let _ = fs::remove_file(&next);
    })
}

/// Removes a file that has this text.
fn remove(root: &Path, name: &str, text: &[u8]) -> Result<(), String> {
    has(root, name, text)?;
    fs::remove_file(root.join(name)).map_err(|e| e.to_string())
}

/// # Errors
/// If a file doesn't have this text, or isn't a file.
fn has(root: &Path, name: &str, text: &[u8]) -> Result<(), String> {
    let is_file = folder::kind(&root.join(name))? == Some(Kind::File);
    let is_same =
        is_file && folder::read_bytes(root, name, text.len()).is_ok_and(|now| now == text);
    is_same.then_some(()).ok_or_else(|| CHANGED.into())
}

/// The SHA-256 of a file, in hex.
pub(crate) fn hash(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

/// The names of files, to find two that are one file on macOS and Windows, where case doesn't count.
#[derive(Clone, Debug, Default)]
pub(crate) struct Names(BTreeMap<String, Name>);

#[derive(Clone, Debug)]
struct Name {
    spelled: String,
    is_folder: bool,
}

impl Names {
    /// # Errors
    /// If there is a file with this name, or one of its folders has another spelling or is a file.
    pub fn add(&mut self, file: &str) -> Result<(), String> {
        self.add_folders_of(file)?;
        self.one(file, false)
    }

    pub fn add_folder(&mut self, folder: &str) -> Result<(), String> {
        self.add_folders_of(folder)?;
        self.one(folder, true)
    }

    fn add_folders_of(&mut self, file: &str) -> Result<(), String> {
        let mut ends = file.match_indices('/');
        ends.try_for_each(|(end, _)| self.one(&file[..end], true))
    }

    pub fn remove(&mut self, file: &str) {
        self.0.remove(&file.to_lowercase());
    }

    fn one(&mut self, name: &str, is_folder: bool) -> Result<(), String> {
        let Some(old) = self.0.get(&name.to_lowercase()) else {
            let spelled = name.to_owned();
            let new = Name { spelled, is_folder };
            self.0.insert(name.to_lowercase(), new);
            return Ok(());
        };
        if old.is_folder && is_folder && old.spelled == name {
            return Ok(());
        }
        Err(if old.spelled == name {
            format!("{name} is already there")
        } else {
            let old = &old.spelled;
            format!("{name} is already there as {old}: some disks take them for one file")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new folder that goes away at the end, with a small game in it.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("kepler-blocks-{name}-{}", std::process::id());
            let root = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join(DOCUMENTS)).unwrap();
            for name in ["entities/b.yaml", "entities/d.yaml", "entities/z.yaml"] {
                fs::write(root.join(name), "old").unwrap();
            }
            Self(root)
        }

        /// All that is there, also folders and files that aren't part of a game.
        fn all(&self) -> BTreeMap<String, Option<String>> {
            let all = folder::list(&self.0, "", MOST).unwrap().into_iter();
            all.map(|(name, kind)| {
                let text = (kind == Kind::File).then(|| fs::read_to_string(self.0.join(&name)));
                (name, text.map(Result::unwrap))
            })
            .collect()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// New files and changed ones, in turn, and one that goes away. That one is the first.
    fn plan() -> Plan {
        let names = [
            "blocks/x/entities/a.yaml",
            "entities/a.yaml",
            "entities/b.yaml",
            "entities/c/c.yaml",
            "entities/d.yaml",
            "playtests/e.json",
        ];
        let mut texts: BTreeMap<_, _> = names.map(|name| (name.into(), Some("new".into()))).into();
        texts.insert("entities/z.yaml".into(), None);
        Plan {
            edits: vec![],
            texts,
            bytes: BTreeMap::new(),
        }
    }

    #[test]
    fn a_write_that_fails_at_any_file_leaves_only_what_others_wrote() {
        for at in plan().texts.keys() {
            let folder = Folder::new("others");
            let root = &folder.0;
            let game = Game::read(root).unwrap();
            let mut expected = folder.all();
            // Somebody else writes the same file just before.
            let result = game.write_with(root, &plan(), |name| {
                if name == at {
                    let path = root.join(name);
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(path, "theirs").unwrap();
                }
            });
            let Refused(problems) = result.unwrap_err();
            assert!(
                problems.len() == 1 && problems[0].starts_with(at.as_str()),
                "{problems:?}"
            );
            for (end, _) in at.match_indices('/') {
                expected.insert(at[..end].into(), None);
            }
            expected.insert(at.clone(), Some("theirs".into()));
            assert_eq!(folder.all(), expected, "{at}");
        }
    }

    #[test]
    fn taking_back_leaves_what_others_changed_since() {
        let folder = Folder::new("since");
        let root = &folder.0;
        let game = Game::read(root).unwrap();
        let mut expected = folder.all();
        // One that the write made, one that it changed, one that it removed, and one that makes it
        // fail.
        let theirs = [
            "entities/a.yaml",
            "entities/b.yaml",
            "entities/z.yaml",
            "playtests/e.json",
        ];
        let result = game.write_with(root, &plan(), |name| {
            if name == "playtests/e.json" {
                fs::create_dir(root.join("playtests")).unwrap();
                for name in theirs {
                    fs::write(root.join(name), "theirs").unwrap();
                }
            }
        });
        let Refused(problems) = result.unwrap_err();
        let undo = |name| format!("{name}: can't undo the change: {CHANGED}");
        assert_eq!(problems[1..3], [undo(theirs[1]), undo(theirs[0])]);
        assert!(
            problems.len() == 4 && problems[3].starts_with("entities/z.yaml: can't undo"),
            "{problems:?}"
        );
        expected.insert("playtests".into(), None);
        expected.extend(theirs.map(|name| (name.into(), Some("theirs".into()))));
        assert_eq!(folder.all(), expected);
    }

    #[test]
    fn a_folder_goes_away_with_its_last_file() {
        let folder = Folder::new("empty");
        let root = &folder.0;
        let names = [
            "entities/x/y/a.yaml",
            "entities/w/a.yaml",
            "playtests/a.json",
        ];
        for name in names {
            fs::create_dir_all(root.join(name).parent().unwrap()).unwrap();
            fs::write(root.join(name), "old").unwrap();
        }
        fs::write(root.join("entities/w/icon.png"), "").unwrap();
        let game = Game::read(root).unwrap();
        let mut expected = folder.all();
        let plan = Plan {
            edits: vec![],
            texts: names.map(|name| (name.into(), None)).into(),
            bytes: BTreeMap::new(),
        };
        game.write(root, &plan).unwrap();
        for name in names.iter().chain(&["entities/x/y", "entities/x"]) {
            expected.remove(*name);
        }
        assert_eq!(folder.all(), expected);
    }

    #[test]
    fn a_file_for_the_next_text_that_is_already_there_stays() {
        let folder = Folder::new("next");
        fs::write(folder.0.join("entities/d.yaml.new"), "theirs").unwrap();
        let game = Game::read(&folder.0).unwrap();
        let before = folder.all();
        let why = game.write(&folder.0, &plan()).unwrap_err().to_string();
        assert!(why.contains("d.yaml.new is already there"), "{why}");
        assert_eq!(folder.all(), before);
    }
}
