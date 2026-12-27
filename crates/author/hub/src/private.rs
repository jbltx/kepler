//! Files that only the user can read, and the secrets in them.
//!
//! A hub writes down where it listens, together with two secrets. A program shows the token, so the
//! hub knows that it runs for the same user. The hub answers with the proof, so the program knows
//! that it found the hub, and not something else that got the port after a crash. Both are new each
//! time that a hub starts, so an old token opens nothing.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

use crate::disk::{LOCAL, PRIVATE};

pub(crate) const ADDRESS: &str = ".kepler/local/address.json";

/// Not `Debug`, so that no message can show it by accident.
#[derive(Serialize, Deserialize)]
pub(crate) struct Address {
    pub port: u16,
    pub token: String,
    pub proof: String,
}

/// 128 random bits, as 32 letters and digits.
pub(crate) fn secret() -> io::Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Compares secrets. The time that it takes doesn't say how much of a guess is right.
pub(crate) fn is_same(a: &[u8], b: &[u8]) -> bool {
    a.ct_eq(b).into()
}

/// Makes the folder for the hub's own files, which no other user can enter, and gives its path. An
/// old one that others can enter is closed to them.
///
/// On Windows it has the rights of the project.
///
/// # Errors
/// If the disk fails, or if the folder is a link: a project from a stranger must not send us to
/// files somewhere else.
pub fn private_folder(project: &Path) -> io::Result<PathBuf> {
    for name in [PRIVATE, LOCAL] {
        match fs::symlink_metadata(project.join(name)) {
            Ok(found) if found.is_symlink() => {
                return Err(io::Error::other(format!("{name} is a link. Remove it")));
            }
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    let folder = project.join(LOCAL);
    fs::create_dir_all(project.join(PRIVATE))?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    match builder.create(&folder) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        made => made?,
    }
    close_to_others(&folder)?;
    Ok(folder)
}

/// Takes the rights of other users to a file or a folder away. Does nothing if there is none, or if
/// it is a link.
pub(crate) fn close_to_others(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let found = match fs::symlink_metadata(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            found => found?,
        };
        let mode = found.permissions().mode();
        if !found.is_symlink() && mode & 0o077 != 0 {
            fs::set_permissions(path, fs::Permissions::from_mode(mode & 0o700))?;
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Opens a file to lock it, or makes it. Whoever can read such a file can lock it too, so other
/// users can't.
///
/// # Errors
/// If the disk fails.
pub fn open_lock(file: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let open = options.open(file)?;
    close_to_others(file)?;
    Ok(open)
}

/// Writes a file that other users can't read. Whoever reads it sees the old or the new one, never
/// half of one.
///
/// On Windows it has the rights of its folder. Those keep other users out of a user's own folders.
///
/// # Errors
/// If the disk fails.
pub fn write_private(file: &Path, bytes: &[u8]) -> io::Result<()> {
    // Another name for each writer, and never an old file, which could be open to others.
    let new = file.with_extension(format!("{}.new", secret()?));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options
        .open(&new)
        .and_then(|mut open| open.write_all(bytes))
        .and_then(|()| fs::rename(&new, file));
    if written.is_err() {
        let _ = fs::remove_file(&new);
    }
    written
}
