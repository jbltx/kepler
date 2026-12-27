//! The part of a checkout that is left if git fails in the middle of its removal.

use std::{
    collections::BTreeMap,
    fs::{self, Metadata},
    io,
    path::{Path, PathBuf},
};

use crate::{Result, run::output};

/// How many files git gets at once, so that the command doesn't get too long.
const AT_ONCE: usize = 500;

/// What may go. Only a look at the folder makes one.
#[derive(Default)]
pub struct Leftovers {
    files: Vec<Seen>,
    /// Each one comes after the folder that it's in.
    folders: Vec<Seen>,
    build: Option<Seen>,
}

/// A file or folder, as it was before anything read it.
struct Seen {
    path: PathBuf,
    about: Metadata,
}

impl Seen {
    /// Whether it's still the same one. A file must also have no change since.
    fn is_same(&self) -> bool {
        fs::symlink_metadata(&self.path).is_ok_and(|now| {
            let same_kind = now.file_type() == self.about.file_type();
            same_kind && identity(&now).is_some_and(|id| Some(id) == identity(&self.about))
        })
    }
}

/// The disk, the number there, and for a file also its size and the time of its last change.
#[cfg(unix)]
fn identity(about: &Metadata) -> Option<[i128; 5]> {
    use std::os::unix::fs::MetadataExt as _;
    let state = [
        about.len().into(),
        about.ctime().into(),
        about.ctime_nsec().into(),
    ];
    let [size, time, nanos] = if about.is_dir() { [0; 3] } else { state };
    Some([about.dev().into(), about.ino().into(), size, time, nanos])
}

/// Without a way to tell, nothing goes.
#[cfg(not(unix))]
fn identity(_: &Metadata) -> Option<[i128; 5]> {
    None
}

impl Leftovers {
    /// Fails if something in the folder isn't in the commit. `pointer` is what the checkout's
    /// `.git` file held: git often leaves it, and it only names the checkout that git forgot.
    pub fn find(root: &Path, commit: &str, pointer: &[u8]) -> Result<Self> {
        let mut found = Self::default();
        let mut tracked = vec![];
        found.walk(root, root, pointer, &mut tracked)?;

        let list = output("git", &["ls-tree", "-r", "-z", "--full-tree", commit])?;
        let committed: BTreeMap<&str, &str> = list
            .split('\0')
            .filter_map(|entry| {
                let (about, file) = entry.split_once('\t')?;
                Some((file, about.rsplit(' ').next()?))
            })
            .collect();
        for some in tracked.chunks(AT_ONCE) {
            let paths: Vec<String> = some
                .iter()
                .map(|file| root.join(file).display().to_string())
                .collect();
            let mut args = vec!["hash-object", "--no-filters", "--"];
            args.extend(paths.iter().map(String::as_str));
            let hashes = output("git", &args)?;
            let hashes: Vec<_> = hashes.lines().collect();
            if hashes.len() != some.len() {
                return Err("git didn't read all files that are left".into());
            }
            for (file, hash) in some.iter().zip(hashes) {
                if committed.get(file.as_str()) != Some(&hash) {
                    return Err(format!("{file} is only here"));
                }
            }
        }
        Ok(found)
    }

    /// Never follows a link: one that is left counts as a file that is only here.
    fn walk(
        &mut self,
        root: &Path,
        folder: &Path,
        pointer: &[u8],
        tracked: &mut Vec<String>,
    ) -> Result {
        let error = |e: io::Error| format!("can't look into {}: {e}", folder.display());
        let about = fs::symlink_metadata(folder).map_err(error)?;
        if !about.is_dir() {
            return Err(format!("{} just changed", folder.display()));
        }
        self.folders.push(Seen {
            path: folder.to_owned(),
            about,
        });
        for entry in fs::read_dir(folder).map_err(error)? {
            let entry = entry.map_err(error)?;
            let about = entry.metadata().map_err(error)?;
            let path = entry.path();
            let file = path.strip_prefix(root).map_err(|e| e.to_string())?;
            let only_here = || format!("{} is only here", file.display());
            if about.is_dir() {
                if file == Path::new("target") {
                    self.build = Some(Seen { path, about });
                } else {
                    self.walk(root, &path, pointer, tracked)?;
                }
                continue;
            }
            if !about.is_file() {
                return Err(only_here());
            }
            if file == Path::new(".git") {
                if fs::read(&path).map_err(error)? != pointer {
                    return Err(only_here());
                }
            } else if entry.file_name() != ".DS_Store" {
                tracked.push(file.to_str().ok_or_else(only_here)?.to_owned());
            }
            self.files.push(Seen { path, about });
        }
        Ok(())
    }

    /// Removes only what was found and didn't change since. A folder that got a new file stays.
    ///
    /// It can still miss an edit, or a link in place of a folder, that comes between the last look at
    /// a path and its removal, and what a program writes to a file that it holds open.
    pub fn remove(&self) -> io::Result<()> {
        if let Some(build) = &self.build {
            self.remove_one(build, |path| fs::remove_dir_all(path))?;
        }
        for file in &self.files {
            self.remove_one(file, |path| fs::remove_file(path))?;
        }
        for folder in self.folders.iter().rev() {
            self.remove_one(folder, |path| fs::remove_dir(path))?;
        }
        Ok(())
    }

    /// Looks at the folders on the way too: a link there would lead to another place.
    fn remove_one(&self, seen: &Seen, remove: impl Fn(&Path) -> io::Result<()>) -> io::Result<()> {
        let mut way = self
            .folders
            .iter()
            .filter(|f| seen.path.starts_with(&f.path));
        if way.all(Seen::is_same) && seen.is_same() {
            remove(&seen.path)
        } else {
            let why = format!("{} just changed", seen.path.display());
            Err(io::Error::other(why))
        }
    }
}
