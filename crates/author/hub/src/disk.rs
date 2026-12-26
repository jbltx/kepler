//! The project's files.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Write},
    path::PathBuf,
};

/// Belongs to the hub. No agent reads or writes there.
pub(crate) const PRIVATE: &str = ".kepler";
/// The part of [`PRIVATE`] that git ignores.
pub(crate) const LOCAL: &str = ".kepler/local";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    /// A link, a device or anything else that the hub must not follow.
    Other,
}

/// How the hub reaches the project's files. Names are relative to the project, with `/` between
/// folders. A test can put its own disk here, one that fails.
///
/// Each write is on the disk when its method returns, and creates the folders it needs. A crash can
/// leave half of an `append` or a `put`, but never half of a `rename`.
pub trait Disk: Send {
    /// What is in a folder. The project itself is `""`. Nothing if there is no such folder.
    ///
    /// # Errors
    /// If the disk fails. The same holds for the other methods.
    fn entries(&self, folder: &str) -> io::Result<Vec<(String, Kind)>>;
    /// `None` if there is no such file.
    fn read(&self, file: &str) -> io::Result<Option<Vec<u8>>>;
    fn append(&mut self, file: &str, bytes: &[u8]) -> io::Result<()>;
    /// Drops what comes after the first `length` bytes.
    fn cut(&mut self, file: &str, length: u64) -> io::Result<()>;
    /// Writes a new file. An old one with this name goes away first, so a link is never followed.
    fn put(&mut self, file: &str, bytes: &[u8]) -> io::Result<()>;
    /// Replaces `to` if it exists.
    fn rename(&mut self, from: &str, to: &str) -> io::Result<()>;
    fn remove(&mut self, file: &str) -> io::Result<()>;
}

/// A project in a folder. While it is open, no other hub can open it.
pub struct Folder {
    root: PathBuf,
    /// Unlocks when it closes, also after a crash.
    _lock: File,
}

impl Folder {
    /// # Errors
    /// If the folder can't be used, another hub has it, or the hub's own files in it are links.
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        let lock = format!("{LOCAL}/lock");
        for name in [PRIVATE, LOCAL, &lock] {
            match fs::symlink_metadata(root.join(name)) {
                Ok(found) if found.is_symlink() => {
                    return Err(io::Error::other(format!("{name} is a link. Remove it.")));
                }
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        // Not `create_dir_all` on the project itself: a wrong path must not become a new project.
        fs::metadata(&root)?;
        fs::create_dir_all(root.join(LOCAL))?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join(lock))?;
        lock.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => {
                io::Error::new(ErrorKind::ResourceBusy, "another hub has this project open")
            }
            fs::TryLockError::Error(e) => e,
        })?;
        let mut folder = Self { root, _lock: lock };
        folder.put(&format!("{LOCAL}/.gitignore"), b"*\n")?;
        Ok(folder)
    }

    fn make_parent(&self, file: &str) -> io::Result<()> {
        match file.rsplit_once('/') {
            Some((folder, _)) => fs::create_dir_all(self.root.join(folder)),
            None => Ok(()),
        }
    }

    /// Makes a new, renamed or removed name survive a power cut. Windows has no such call.
    fn sync_parent(&self, file: &str) -> io::Result<()> {
        if cfg!(unix) {
            let folder = file.rsplit_once('/').map_or("", |(folder, _)| folder);
            File::open(self.root.join(folder))?.sync_all()?;
        }
        Ok(())
    }
}

impl Disk for Folder {
    fn entries(&self, folder: &str) -> io::Result<Vec<(String, Kind)>> {
        let items = match fs::read_dir(self.root.join(folder)) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
            items => items?,
        };
        let mut found = Vec::new();
        for item in items {
            let item = item?;
            // This doesn't follow links.
            let kind = item.file_type()?;
            // A name that isn't Unicode can't be the name of a document.
            if let Ok(name) = item.file_name().into_string() {
                let kind = if kind.is_file() {
                    Kind::File
                } else if kind.is_dir() {
                    Kind::Folder
                } else {
                    Kind::Other
                };
                found.push((name, kind));
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(found)
    }

    fn read(&self, file: &str) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.root.join(file)) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            bytes => bytes.map(Some),
        }
    }

    fn append(&mut self, file: &str, bytes: &[u8]) -> io::Result<()> {
        self.make_parent(file)?;
        let path = self.root.join(file);
        let is_new = !path.exists();
        let mut open = OpenOptions::new().create(true).append(true).open(path)?;
        open.write_all(bytes)?;
        open.sync_all()?;
        if is_new {
            self.sync_parent(file)?;
        }
        Ok(())
    }

    fn cut(&mut self, file: &str, length: u64) -> io::Result<()> {
        let open = OpenOptions::new().write(true).open(self.root.join(file))?;
        open.set_len(length)?;
        open.sync_all()
    }

    fn put(&mut self, file: &str, bytes: &[u8]) -> io::Result<()> {
        self.make_parent(file)?;
        let path = self.root.join(file);
        match fs::remove_file(&path) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut open = OpenOptions::new().create_new(true).write(true).open(path)?;
        open.write_all(bytes)?;
        open.sync_all()
    }

    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        self.make_parent(to)?;
        fs::rename(self.root.join(from), self.root.join(to))?;
        self.sync_parent(to)
    }

    fn remove(&mut self, file: &str) -> io::Result<()> {
        fs::remove_file(self.root.join(file))?;
        self.sync_parent(file)
    }
}

/// Why a document can't be used. The hub leaves such a file alone.
pub(crate) enum Blocked {
    Disk(io::Error),
    File(&'static str),
}

impl From<io::Error> for Blocked {
    fn from(e: io::Error) -> Self {
        Self::Disk(e)
    }
}

/// How the disk spells a document, and whether it is there.
///
/// Case doesn't count in a [`Path`](kepler_protocol::Path), but it does on Linux. This also looks at
/// each folder on the way, so that no link leads out of the project. A link inside it is refused
/// too: it would give one document two names, and then conflicts go unseen.
pub(crate) fn locate(disk: &dyn Disk, doc: &str) -> Result<(String, bool), Blocked> {
    let mut found = String::new();
    let mut rest = doc.split('/').peekable();
    while let Some(name) = rest.next() {
        let entries = disk.entries(&found)?;
        let mut same = entries.iter().filter(|(e, _)| e.eq_ignore_ascii_case(name));
        let entry = same.next();
        if same.next().is_some() {
            return Err(Blocked::File(
                "two files or folders differ only in case. Rename one by hand",
            ));
        }
        if !found.is_empty() {
            found.push('/');
        }
        match (entry, rest.peek().is_some()) {
            (None, _) => {
                found.push_str(name);
                for name in rest {
                    found.push('/');
                    found.push_str(name);
                }
                return Ok((found, false));
            }
            (Some((_, Kind::Other)), _) => {
                return Err(Blocked::File("the hub doesn't follow links"));
            }
            (Some((_, Kind::File)), true) => {
                return Err(Blocked::File("one of its folders is a document"));
            }
            (Some((_, Kind::Folder)), false) => return Err(Blocked::File("this is a folder")),
            (Some((name, _)), _) => found.push_str(name),
        }
    }
    Ok((found, true))
}
