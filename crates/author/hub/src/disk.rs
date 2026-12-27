//! The project's files.

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read, Seek, SeekFrom, Write},
    path::PathBuf,
};

use crate::{
    LOG,
    private::{close_to_others, open_lock, private_folder},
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
    /// Anything with a name that isn't Unicode. The name has U+FFFD in place of those bytes, so it
    /// opens nothing and is no document. It is listed so that a check that must not skip a file
    /// sees it.
    BadName,
}

/// How the hub reaches the project's files. Names are relative to the project, with `/` between
/// folders. A test can put its own disk here, one that fails.
///
/// A write is safe from a power cut only after a sync: `sync_file` for what is in a file, and
/// `sync_folder` for the names in a folder, so for each new, renamed or removed file and folder.
/// Without a power cut, a crash can leave half of an `append` or a `put`, but never half of
/// anything else.
pub trait Disk: Send {
    /// What is in a folder. The project itself is `""`. Nothing if there is no such folder.
    ///
    /// # Errors
    /// If the disk fails. The same holds for the other methods.
    fn entries(&self, folder: &str) -> io::Result<Vec<(String, Kind)>>;
    /// The first `limit` bytes of a file, or all if it has fewer. `None` if there is no such file.
    ///
    /// This must not take memory for the rest: anybody can put a very large file into the project.
    fn read(&self, file: &str, limit: usize) -> io::Result<Option<Vec<u8>>>;
    /// Reads a part of a file, from a place on. Gives how many bytes it read. That can be fewer than
    /// there is room for, and is 0 only at the end of the file, or without room.
    fn read_at(&self, file: &str, from: u64, into: &mut [u8]) -> io::Result<usize>;
    /// Makes one folder in a folder that is there. Does nothing if it is there already.
    fn make_folder(&mut self, folder: &str) -> io::Result<()>;
    /// Makes the file if there is none.
    fn append(&mut self, file: &str, bytes: &[u8]) -> io::Result<()>;
    /// Drops what comes after the first `length` bytes.
    fn cut(&mut self, file: &str, length: u64) -> io::Result<()>;
    /// Writes a new file. An old one with this name goes away first, so a link is never followed.
    fn put(&mut self, file: &str, bytes: &[u8]) -> io::Result<()>;
    /// Replaces `to` if it exists. The file keeps the rights that `to` had, so a document that
    /// other users can't read stays like that.
    fn rename(&mut self, from: &str, to: &str) -> io::Result<()>;
    fn remove(&mut self, file: &str) -> io::Result<()>;
    fn sync_file(&mut self, file: &str) -> io::Result<()>;
    /// Does nothing if there is no such folder: then the folder above has the news.
    fn sync_folder(&mut self, folder: &str) -> io::Result<()>;
}

/// The folders on the way to a file, from the project itself on.
fn folders(file: &str) -> impl Iterator<Item = &str> {
    let below = file.match_indices('/').map(|(end, _)| &file[..end]);
    std::iter::once("").chain(below)
}

pub(crate) fn make_folders(disk: &mut dyn Disk, file: &str) -> io::Result<()> {
    folders(file)
        .skip(1)
        .try_for_each(|folder| disk.make_folder(folder))
}

/// Makes a new, renamed or removed name survive a power cut.
///
/// This syncs each folder on the way, also one that was there before: whoever made it maybe didn't
/// sync it.
pub(crate) fn sync_names(disk: &mut dyn Disk, file: &str) -> io::Result<()> {
    folders(file).try_for_each(|folder| disk.sync_folder(folder))
}

/// A project in a folder. While it is open, no other hub can open it.
pub struct Folder {
    root: PathBuf,
    /// Unlocks when it closes, also after a crash. `None` if this is only for reading.
    lock: Option<File>,
}

impl Folder {
    /// # Errors
    /// If the folder can't be used, another hub has it, or the hub's own files in it are links.
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let mut folder = Self::unlocked(root)?;
        private_folder(&folder.root)?;
        let lock = open_lock(&folder.root.join(LOCAL).join("lock"))?;
        close_to_others(&folder.root.join(LOG))?;
        lock.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => {
                io::Error::new(ErrorKind::ResourceBusy, "another hub has this project open")
            }
            fs::TryLockError::Error(e) => e,
        })?;
        folder.lock = Some(lock);
        // The first write to the log syncs the names of all these.
        let ignore = format!("{LOCAL}/.gitignore");
        folder.put(&ignore, b"*\n")?;
        folder.sync_file(&ignore)?;
        Ok(folder)
    }

    /// Without the lock, for somebody who only reads. This changes nothing on the disk.
    pub(crate) fn unlocked(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        for name in [PRIVATE, LOCAL, &format!("{LOCAL}/lock")] {
            match fs::symlink_metadata(root.join(name)) {
                Ok(found) if found.is_symlink() => {
                    return Err(io::Error::other(format!("{name} is a link. Remove it.")));
                }
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        // A wrong path must not become a new project.
        fs::metadata(&root)?;
        Ok(Self { root, lock: None })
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
            let kind = match item.file_name().into_string() {
                Ok(name) if kind.is_file() => (name, Kind::File),
                Ok(name) if kind.is_dir() => (name, Kind::Folder),
                Ok(name) => (name, Kind::Other),
                Err(name) => (name.to_string_lossy().into_owned(), Kind::BadName),
            };
            found.push(kind);
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(found)
    }

    fn read(&self, file: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
        let open = match File::open(self.root.join(file)) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            open => open?,
        };
        let size = usize::try_from(open.metadata()?.len()).unwrap_or(limit);
        let mut bytes = Vec::new();
        // The hub keeps the text, so this must not have room to spare.
        bytes.try_reserve_exact(size.min(limit))?;
        open.take(limit as u64).read_to_end(&mut bytes)?;
        Ok(Some(bytes))
    }

    fn read_at(&self, file: &str, from: u64, into: &mut [u8]) -> io::Result<usize> {
        let mut open = File::open(self.root.join(file))?;
        open.seek(SeekFrom::Start(from))?;
        open.read(into)
    }

    fn make_folder(&mut self, folder: &str) -> io::Result<()> {
        match fs::create_dir(self.root.join(folder)) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
            made => made,
        }
    }

    /// Only the log grows. It has the text of all documents, so a new one is private.
    fn append(&mut self, file: &str, bytes: &[u8]) -> io::Result<()> {
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(self.root.join(file))?.write_all(bytes)
    }

    fn cut(&mut self, file: &str, length: u64) -> io::Result<()> {
        let open = OpenOptions::new().write(true).open(self.root.join(file))?;
        open.set_len(length)
    }

    fn put(&mut self, file: &str, bytes: &[u8]) -> io::Result<()> {
        let path = self.root.join(file);
        match fs::remove_file(&path) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut open = OpenOptions::new().create_new(true).write(true).open(path)?;
        open.write_all(bytes)
    }

    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        let (from, to) = (self.root.join(from), self.root.join(to));
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            let rights = |found: fs::Metadata| (found.permissions().mode() & 0o777, found.gid());
            let old = match fs::symlink_metadata(&to) {
                Err(e) if e.kind() == ErrorKind::NotFound => None,
                old => Some(rights(old?)),
            };
            if let Some((mode, gid)) = old
                && (mode, gid) != rights(fs::symlink_metadata(&from)?)
            {
                // Open before that, because maybe nobody can write to it afterwards.
                let open = OpenOptions::new().write(true).open(&from)?;
                take_rights(&open, mode, gid, |open, gid| {
                    std::os::unix::fs::fchown(open, None, Some(gid))
                })?;
                open.sync_all()?;
            }
        }
        fs::rename(from, to)
    }

    fn remove(&mut self, file: &str) -> io::Result<()> {
        fs::remove_file(self.root.join(file))
    }

    fn sync_file(&mut self, file: &str) -> io::Result<()> {
        // Windows syncs only a file that is open for writing.
        let open = OpenOptions::new().write(true).open(self.root.join(file))?;
        open.sync_all()
    }

    fn sync_folder(&mut self, folder: &str) -> io::Result<()> {
        // Windows has no such call.
        if cfg!(unix) {
            match File::open(self.root.join(folder)) {
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                open => open?.sync_all()?,
            }
        }
        Ok(())
    }
}

/// Gives a new file the mode and group of the one it replaces. The new file is made in
/// [`LOCAL`], so it can have another group. Group bits then open it to the wrong people, so they
/// go if the group can't follow.
#[cfg(unix)]
fn take_rights(
    open: &File,
    mode: u32,
    gid: u32,
    chown: impl FnOnce(&File, u32) -> io::Result<()>,
) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let found = open.metadata()?;
    let mode = if found.gid() == gid || chown(open, gid).is_ok() {
        mode
    } else {
        mode & !0o070
    };
    open.set_permissions(fs::Permissions::from_mode(mode))
}

/// A file from a place on, without all of it in memory.
pub(crate) struct Reader<'a> {
    pub disk: &'a dyn Disk,
    pub file: &'a str,
    pub at: u64,
}

impl Read for Reader<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let count = self.disk.read_at(self.file, self.at, into)?;
        self.at += count as u64;
        Ok(count)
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

/// The folders that a call looked into, so that it lists each one once. A folder can have many
/// documents, and each of them needs the list.
///
/// By folder, and then by the name in lower case.
#[derive(Default)]
pub(crate) struct Listed(BTreeMap<String, BTreeMap<String, Vec<(String, Kind)>>>);

impl Listed {
    /// What has this name in a folder, whatever its case.
    fn find(&mut self, disk: &dyn Disk, folder: &str, name: &str) -> io::Result<&[(String, Kind)]> {
        if !self.0.contains_key(folder) {
            let mut names = BTreeMap::<_, Vec<_>>::new();
            for entry in disk.entries(folder)? {
                // Such a name is no document, and it can't be opened.
                if entry.1 == Kind::BadName {
                    continue;
                }
                let name = entry.0.to_ascii_lowercase();
                names.entry(name).or_default().push(entry);
            }
            self.0.insert(folder.into(), names);
        }
        let names = self.0.get(folder);
        let same = names.and_then(|names| names.get(&name.to_ascii_lowercase()));
        Ok(same.map_or(&[], Vec::as_slice))
    }
}

/// How the disk spells a document, and whether it is there.
///
/// Case doesn't count in a [`Path`](kepler_protocol::Path), but it does on Linux. This also looks at
/// each folder on the way, so that no link leads out of the project. A link inside it is refused
/// too: it would give one document two names, and then conflicts go unseen.
pub(crate) fn locate(
    disk: &dyn Disk,
    listed: &mut Listed,
    doc: &str,
) -> Result<(String, bool), Blocked> {
    match find(disk, listed, doc)? {
        (_, Some(Kind::Folder)) => Err(Blocked::File("this is a folder")),
        (name, kind) => Ok((name, kind.is_some())),
    }
}

/// The same for a folder.
pub(crate) fn locate_folder(disk: &dyn Disk, folder: &str) -> Result<(String, bool), Blocked> {
    match find(disk, &mut Listed::default(), folder)? {
        (_, Some(Kind::File)) => Err(Blocked::File("this must be a folder")),
        (name, kind) => Ok((name, kind.is_some())),
    }
}

fn find(
    disk: &dyn Disk,
    listed: &mut Listed,
    doc: &str,
) -> Result<(String, Option<Kind>), Blocked> {
    let mut last = None;
    let mut found = String::new();
    let mut rest = doc.split('/').peekable();
    while let Some(name) = rest.next() {
        let entry = match listed.find(disk, &found, name)? {
            [] => None,
            [entry] => Some(entry),
            _ => {
                return Err(Blocked::File(
                    "two files or folders differ only in case. Rename one by hand",
                ));
            }
        };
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
                return Ok((found, None));
            }
            (Some((_, Kind::Other)), _) => {
                return Err(Blocked::File("the hub doesn't follow links"));
            }
            (Some((_, Kind::File)), true) => {
                return Err(Blocked::File("one of its folders is a document"));
            }
            (Some((name, kind)), _) => {
                found.push_str(name);
                last = Some(*kind);
            }
        }
    }
    Ok((found, last))
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    use super::*;

    fn file(name: &str) -> (PathBuf, File) {
        let path = std::env::temp_dir().join(format!("kepler-hub-{}-{name}", std::process::id()));
        drop(fs::remove_file(&path));
        let open = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
            .unwrap();
        open.set_permissions(fs::Permissions::from_mode(0o600))
            .unwrap();
        (path, open)
    }

    fn mode(open: &File) -> u32 {
        open.metadata().unwrap().permissions().mode() & 0o777
    }

    // Making a file with another group needs a second group, which a test can't count on. So
    // these fake the chown.
    #[test]
    fn group_bits_go_when_the_group_cant_follow() {
        let (path, open) = file("lost-group");
        let other = open.metadata().unwrap().gid().wrapping_add(1);
        take_rights(&open, 0o640, other, |_, _| Err(io::Error::other("no"))).unwrap();
        assert_eq!(mode(&open), 0o600);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn group_bits_stay_when_the_group_follows() {
        let (path, open) = file("new-group");
        let other = open.metadata().unwrap().gid().wrapping_add(1);
        let mut asked = None;
        take_rights(&open, 0o640, other, |_, gid| {
            asked = Some(gid);
            Ok(())
        })
        .unwrap();
        assert_eq!((asked, mode(&open)), (Some(other), 0o640));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_same_group_needs_no_chown() {
        let (path, open) = file("same-group");
        let gid = open.metadata().unwrap().gid();
        take_rights(&open, 0o640, gid, |_, _| panic!("no chown")).unwrap();
        assert_eq!(mode(&open), 0o640);
        fs::remove_file(path).unwrap();
    }
}
