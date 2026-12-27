//! The part of a checkout that is left if git fails in the middle of its removal.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use crate::{Result, run::output};

/// How many files git gets at once, so that the command doesn't get too long.
const AT_ONCE: usize = 500;

/// What may go. Only a look at the folder makes one.
#[derive(Default)]
pub struct Leftovers {
    files: Vec<PathBuf>,
    /// Each one comes after the folder that it's in.
    folders: Vec<PathBuf>,
    build: Option<PathBuf>,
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
        self.folders.push(folder.to_owned());
        for entry in fs::read_dir(folder).map_err(error)? {
            let entry = entry.map_err(error)?;
            let kind = entry.file_type().map_err(error)?;
            let path = entry.path();
            let file = path.strip_prefix(root).map_err(|e| e.to_string())?;
            let only_here = || format!("{} is only here", file.display());
            if kind.is_dir() {
                if file == Path::new("target") {
                    self.build = Some(path);
                } else {
                    self.walk(root, &path, pointer, tracked)?;
                }
                continue;
            }
            if !kind.is_file() {
                return Err(only_here());
            }
            if file == Path::new(".git") {
                if fs::read(&path).map_err(error)? != pointer {
                    return Err(only_here());
                }
            } else if entry.file_name() != ".DS_Store" {
                tracked.push(file.to_str().ok_or_else(only_here)?.to_owned());
            }
            self.files.push(path);
        }
        Ok(())
    }

    /// The build folder. It takes long, so look again before the rest goes.
    pub fn remove_build(&self) -> io::Result<()> {
        self.build.as_ref().map_or(Ok(()), fs::remove_dir_all)
    }

    /// Removes only what was found. A folder that got a new file in the meantime stays.
    pub fn remove(&self) -> io::Result<()> {
        self.files.iter().try_for_each(fs::remove_file)?;
        self.folders.iter().rev().try_for_each(fs::remove_dir)
    }
}
