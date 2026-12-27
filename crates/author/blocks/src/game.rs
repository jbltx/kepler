//! The files of a game that blocks touch.

use std::{
    collections::BTreeMap,
    fs,
    fs::OpenOptions,
    io::{self, Write},
    path::Path,
};

use kepler_content::{Format, Load, MAX_TEXT, Report, check, load};

use crate::folder::{self, Kind};
use crate::{Plan, Refused};

/// Where the documents of a game are.
pub(crate) const DOCUMENTS: &str = "entities";
/// Where a game keeps each block as it came, to compare with later. Nothing plays these files.
pub(crate) const KEPT: &str = "blocks";
const FOLDERS: [&str; 3] = [DOCUMENTS, "playtests", KEPT];

/// The most files and folders in each of these folders.
const MOST: usize = 100_000;

/// A game as it is before a block changes it.
#[derive(Clone, Debug, Default)]
pub struct Game {
    /// By the path in the game. Only texts that a block could change or that say something about it.
    pub(crate) files: BTreeMap<String, String>,
    /// Those of all files, also of links and images.
    pub(crate) names: Names,
}

impl Game {
    /// A game in memory, by the paths of its files.
    #[must_use]
    pub fn new(files: BTreeMap<String, String>) -> Self {
        let mut names = Names::default();
        for name in files.keys() {
            // Two that are already there aren't the fault of a block.
            let _ = names.add(name);
        }
        Self { files, names }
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
                if kind == Kind::File && (folder == KEPT || Format::of(&name).is_some()) {
                    let text = folder::read(root, &name, MAX_TEXT).map_err(Refused::one)?;
                    game.files.insert(name, text);
                }
            }
        }
        Ok(game)
    }

    /// Writes what a plan for this game says, all or nothing.
    ///
    /// # Errors
    /// If a file isn't as it was when the game was read, or the disk fails. Then it puts back what
    /// it already wrote.
    pub fn write(&self, root: &Path, plan: &Plan) -> Result<(), Refused> {
        let texts = &plan.texts;
        // On some disks, a new file already seems to be there under the name of one that goes away.
        // Writing it still fails if there is another one.
        let renamed = |name: &str| {
            let mut gone = texts.iter().filter(|(_, text)| text.is_none());
            !self.files.contains_key(name) && gone.any(|(old, _)| old.eq_ignore_ascii_case(name))
        };
        let files = texts.keys().filter(|name| !renamed(name));
        let changed = files.filter_map(|name| self.differs(root, name));
        Refused::unless(changed.collect(), ())?;
        // First what goes away: a new file can have its name in other letters.
        let (gone, new): (Vec<_>, Vec<_>) = texts.iter().partition(|(_, text)| text.is_none());
        let mut done = vec![];
        for (name, text) in gone.into_iter().chain(new) {
            let old = self.files.get(name);
            done.push(name);
            if let Err(why) = put(root, name, text.as_deref(), old.is_some()) {
                // It could be half there. But if somebody else made it just now, it isn't ours.
                if why.kind() == io::ErrorKind::AlreadyExists {
                    done.pop();
                }
                let mut problems = vec![format!("{name}: {why}")];
                for name in done.into_iter().rev() {
                    let old = self.files.get(name).map(String::as_str);
                    if let Err(why) = put(root, name, old, old.is_some()) {
                        problems.push(format!("{name}: can't undo the change: {why}"));
                    }
                }
                return Err(Refused(problems));
            }
        }
        Ok(())
    }

    /// Why a file can't be written, if it can't.
    fn differs(&self, root: &Path, name: &str) -> Option<String> {
        for (end, _) in name.match_indices('/') {
            let folder = &name[..end];
            match folder::kind(&root.join(folder)) {
                Ok(None) => break,
                Ok(Some(Kind::Folder)) => {}
                Ok(Some(_)) => return Some(format!("`{folder}` isn't a folder")),
                Err(why) => return Some(why),
            }
        }
        let is_same = match (folder::kind(&root.join(name)), self.files.get(name)) {
            (Ok(None), None) => true,
            (Ok(Some(Kind::File)), Some(old)) => {
                folder::read(root, name, MAX_TEXT).is_ok_and(|text| text == *old)
            }
            _ => false,
        };
        (!is_same).then(|| format!("{name}: somebody changed it in the meantime. Try again"))
    }

    /// The documents of the game, as `kepler-content` sees them.
    pub(crate) fn reports(&self) -> Vec<Report> {
        let below = format!("{DOCUMENTS}/");
        let files = self
            .files
            .iter()
            .filter(|(name, _)| name.starts_with(&below));
        files
            .filter_map(|(name, text)| Some(check(name, text, Format::of(name)?)))
            .collect()
    }

    pub(crate) fn load(&self) -> Load {
        load(self.reports())
    }
}

/// Writes a whole file or nothing, and never through a link. Removes it if there is no text.
fn put(root: &Path, name: &str, text: Option<&str>, replaces: bool) -> io::Result<()> {
    let path = root.join(name);
    let Some(text) = text else {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            removed => removed,
        };
    };
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let new = |path: &Path| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(text.as_bytes())
    };
    if !replaces {
        return new(&path);
    }
    // No document ends like this, so nothing reads it.
    let next = root.join(format!("{name}.new"));
    new(&next)
        .and_then(|()| fs::rename(&next, &path))
        .inspect_err(|e| {
            if e.kind() != io::ErrorKind::AlreadyExists {
                let _ = fs::remove_file(&next);
            }
        })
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
