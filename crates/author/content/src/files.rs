//! Where the files of a folder come from: the disk, or memory, such as the files that a web page
//! fetched. A browser has no file system.

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::{Component, Path};

/// What is at a path. A link isn't followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Entry {
    File,
    Folder,
    /// A symbolic link, which could lead out of the folder or in a circle.
    Link,
    /// Such as a pipe or a socket: whoever opens it could wait forever.
    Other,
}

/// Reads files and folders.
pub trait Files {
    /// What is at `path`.
    ///
    /// # Errors
    /// `NotFound` if nothing is there.
    fn entry(&self, path: &Path) -> io::Result<Entry>;

    /// At most `limit` bytes of the file at `path`.
    ///
    /// # Errors
    /// If it isn't a file that can be read.
    fn read(&self, path: &Path, limit: u64) -> io::Result<Vec<u8>>;

    /// The whole file at `path`, which may have at most `most` bytes. A part of a file would read
    /// as a shorter one that is whole, and lose what it says at its end.
    ///
    /// # Errors
    /// As [`read`](Self::read), or `FileTooLarge` if it has more than `most` bytes.
    fn read_whole(&self, path: &Path, most: u64) -> io::Result<Vec<u8>> {
        // One byte more than allowed is enough to see that it's too long.
        let bytes = self.read(path, most.saturating_add(1))?;
        if bytes.len() as u64 > most {
            let message = format!("{} has more than {most} bytes", path.display());
            return Err(io::Error::new(io::ErrorKind::FileTooLarge, message));
        }
        Ok(bytes)
    }

    /// The names in the folder at `path`, each with what it is, in no given order.
    ///
    /// # Errors
    /// If it isn't a folder that can be read, or a name isn't valid Unicode.
    fn list(&self, path: &Path) -> io::Result<Vec<(String, Entry)>>;
}

/// The file system of the machine.
#[derive(Clone, Copy, Debug, Default)]
pub struct Disk;

fn entry_of(kind: std::fs::FileType) -> Entry {
    if kind.is_symlink() {
        Entry::Link
    } else if kind.is_dir() {
        Entry::Folder
    } else if kind.is_file() {
        Entry::File
    } else {
        Entry::Other
    }
}

impl Files for Disk {
    fn entry(&self, path: &Path) -> io::Result<Entry> {
        path.symlink_metadata()
            .map(|meta| entry_of(meta.file_type()))
    }

    fn read(&self, path: &Path, limit: u64) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(limit)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn list(&self, path: &Path) -> io::Result<Vec<(String, Entry)>> {
        let mut names = Vec::new();
        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            // Without a readable name, nobody could find the file in a report.
            let Ok(name) = entry.file_name().into_string() else {
                let message = "a file name isn't valid Unicode";
                return Err(io::Error::new(io::ErrorKind::InvalidData, message));
            };
            names.push((name, entry_of(entry.file_type()?)));
        }
        Ok(names)
    }
}

/// Files in memory, by their path relative to the root, with `/` in between, such as
/// `documents/game.yaml`. A folder is there when a file is in it. The root is the empty path.
#[derive(Clone, Debug, Default)]
pub struct Memory {
    files: BTreeMap<String, Vec<u8>>,
}

impl Memory {
    /// # Errors
    /// `InvalidInput` if a path isn't written in its one plain form, such as `/a`, `a//b`,
    /// `a/./b` or `a/../b`. Listing a folder could then name the folder itself as its child, and
    /// a walk would never end.
    pub fn new(files: BTreeMap<String, Vec<u8>>) -> io::Result<Self> {
        for name in files.keys() {
            if name.is_empty() || Self::key(Path::new(name)).as_ref() != Some(name) {
                let message = format!("{name:?} isn't a plain path from the root");
                return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
            }
        }
        Ok(Self { files })
    }

    /// `path` as a key, or `None` for a path that can't name a file here, such as one with `..`.
    fn key(path: &Path) -> Option<String> {
        let mut parts = Vec::new();
        for component in path.components() {
            match component {
                Component::Normal(part) => parts.push(part.to_str()?),
                Component::CurDir => {}
                _ => return None,
            }
        }
        Some(parts.join("/"))
    }

    fn missing(path: &Path) -> io::Error {
        let message = format!("{} isn't there", path.display());
        io::Error::new(io::ErrorKind::NotFound, message)
    }

    /// The files under the folder `key`, with their paths from it.
    fn under<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        let prefix = if key.is_empty() {
            String::new()
        } else {
            format!("{key}/")
        };
        self.files
            .range(prefix.clone()..)
            .map(|(name, _)| name.as_str())
            .take_while(move |name| name.starts_with(&prefix))
            .map(move |name| &name[key.len() + usize::from(!key.is_empty())..])
    }
}

impl Files for Memory {
    fn entry(&self, path: &Path) -> io::Result<Entry> {
        let key = Self::key(path).ok_or_else(|| Self::missing(path))?;
        if self.files.contains_key(&key) {
            Ok(Entry::File)
        } else if self.under(&key).next().is_some() || key.is_empty() {
            Ok(Entry::Folder)
        } else {
            Err(Self::missing(path))
        }
    }

    fn read(&self, path: &Path, limit: u64) -> io::Result<Vec<u8>> {
        let bytes = Self::key(path)
            .and_then(|key| self.files.get(&key))
            .ok_or_else(|| Self::missing(path))?;
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        Ok(bytes[..bytes.len().min(limit)].to_vec())
    }

    fn list(&self, path: &Path) -> io::Result<Vec<(String, Entry)>> {
        if self.entry(path)? != Entry::Folder {
            let message = format!("{} isn't a folder", path.display());
            return Err(io::Error::new(io::ErrorKind::NotADirectory, message));
        }
        let key = Self::key(path).unwrap_or_default();
        let mut names: Vec<(String, Entry)> = self
            .under(&key)
            .map(|rest| match rest.split_once('/') {
                Some((folder, _)) => (folder.to_owned(), Entry::Folder),
                None => (rest.to_owned(), Entry::File),
            })
            .collect();
        names.dedup();
        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Memory {
        Memory::new(BTreeMap::from([
            ("project.toml".to_owned(), b"name".to_vec()),
            ("documents/game.yaml".to_owned(), b"kind".to_vec()),
            ("documents/more/scene.json".to_owned(), b"{}".to_vec()),
            ("documents-old.txt".to_owned(), vec![]),
        ]))
        .unwrap()
    }

    #[test]
    fn memory_refuses_a_path_that_would_list_a_folder_in_itself() {
        for name in [
            "",
            ".",
            "./game.yaml",
            "documents/./game.yaml",
            "documents/.",
            "documents//game.yaml",
            "documents/",
            "/documents/game.yaml",
            "//game.yaml",
            "../game.yaml",
            "documents/../game.yaml",
            "documents/..",
        ] {
            let files = BTreeMap::from([(name.to_owned(), vec![])]);
            let error = Memory::new(files).expect_err(name);
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{name:?}");
            assert!(error.to_string().contains(name), "{error}");
        }
        // Names that only start with a dot are plain.
        let files = BTreeMap::from([("documents/.hidden/..game.yaml".to_owned(), vec![])]);
        assert!(Memory::new(files).is_ok());
    }

    #[test]
    fn memory_knows_files_and_the_folders_they_are_in() {
        let files = memory();
        let at = |path: &str| files.entry(Path::new(path)).ok();
        assert_eq!(at(""), Some(Entry::Folder));
        assert_eq!(at("documents"), Some(Entry::Folder));
        assert_eq!(at("./documents/more"), Some(Entry::Folder));
        assert_eq!(at("documents/game.yaml"), Some(Entry::File));
        assert_eq!(at("documents/gam"), None);
        assert_eq!(at("../project.toml"), None);
        assert_eq!(at("/project.toml"), None);
    }

    #[test]
    fn memory_lists_a_folder_once_per_name() {
        let files = memory();
        let mut names = files.list(Path::new("documents")).unwrap();
        names.sort();
        let want = [
            ("game.yaml".to_owned(), Entry::File),
            ("more".to_owned(), Entry::Folder),
        ];
        assert_eq!(names, want);
        let mut root = files.list(Path::new("")).unwrap();
        root.sort();
        assert_eq!(root.len(), 3, "{root:?}");
        assert!(files.list(Path::new("project.toml")).is_err());
    }

    #[test]
    fn memory_reads_no_more_than_the_limit() {
        let files = memory();
        assert_eq!(files.read(Path::new("project.toml"), 2).unwrap(), b"na");
        assert_eq!(files.read(Path::new("project.toml"), 99).unwrap(), b"name");
        assert!(files.read(Path::new("documents"), 9).is_err());
    }

    fn refuses_more_than_the_most(files: &dyn Files, path: &Path) {
        assert_eq!(files.read_whole(path, 4).unwrap(), b"name");
        let error = files.read_whole(path, 3).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge, "{error}");
        assert!(error.to_string().contains("more than 3 bytes"), "{error}");
        assert_eq!(files.read_whole(path, 0).unwrap_err().kind(), error.kind());
    }

    #[test]
    fn memory_reads_a_whole_file_or_refuses_it() {
        let files = memory();
        refuses_more_than_the_most(&files, Path::new("project.toml"));
        let missing = files.read_whole(Path::new("gone.toml"), 9).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn the_disk_reads_a_whole_file_or_refuses_it() {
        let folder = std::env::temp_dir().join(format!("kepler-files-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("project.toml");
        std::fs::write(&path, b"name").unwrap();
        refuses_more_than_the_most(&Disk, &path);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
