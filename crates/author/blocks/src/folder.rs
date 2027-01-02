//! Reads folders that nobody has checked yet.

use std::{fs, fs::File, io::ErrorKind, io::Read, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    File,
    Folder,
    /// A link, a device or a pipe. Nothing here opens one.
    Other,
}

/// What is at a path itself, not where a link there leads.
pub(crate) fn kind(path: &Path) -> Result<Option<Kind>, String> {
    match fs::symlink_metadata(path) {
        Ok(found) => Ok(Some(kind_of(found.file_type()))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn kind_of(kind: fs::FileType) -> Kind {
    if kind.is_file() {
        Kind::File
    } else if kind.is_dir() {
        Kind::Folder
    } else {
        Kind::Other
    }
}

/// Everything below `start` in `root`, by name, with `/` between folders. `start` is empty for all of
/// it. Links are listed and not followed.
///
/// # Errors
/// If there are more than `most`, or a name isn't Unicode.
pub(crate) fn list(root: &Path, start: &str, most: usize) -> Result<Vec<(String, Kind)>, String> {
    let mut found = vec![];
    let mut folders = vec![start.to_owned()];
    // Not a recursive function, so that the depth of the folders doesn't matter.
    while let Some(folder) = folders.pop() {
        let fail = |e: std::io::Error| format!("{}: {e}", root.join(&folder).display());
        for entry in fs::read_dir(root.join(&folder)).map_err(fail)? {
            let entry = entry.map_err(fail)?;
            let Ok(name) = entry.file_name().into_string() else {
                return Err(format!("`{folder}` has a name that isn't valid Unicode"));
            };
            // Finder on a Mac puts it everywhere.
            if name == ".DS_Store" {
                continue;
            }
            let name = if folder.is_empty() {
                name
            } else {
                format!("{folder}/{name}")
            };
            let kind = kind_of(entry.file_type().map_err(fail)?);
            if kind == Kind::Folder {
                folders.push(name.clone());
            }
            found.push((name, kind));
            if found.len() > most {
                return Err(format!("it has more than {most} files and folders"));
            }
        }
    }
    found.sort_unstable();
    Ok(found)
}

/// A text file with at most `most` bytes. It never takes memory for more.
pub(crate) fn read(root: &Path, name: &str, most: usize) -> Result<String, String> {
    let bytes = read_bytes(root, name, most)?;
    String::from_utf8(bytes).map_err(|_| format!("{name}: it isn't UTF-8"))
}

/// The same for a file that holds bytes.
pub(crate) fn read_bytes(root: &Path, name: &str, most: usize) -> Result<Vec<u8>, String> {
    let fail = |e: std::io::Error| format!("{name}: {e}");
    let mut bytes = vec![];
    let file = File::open(root.join(name)).map_err(fail)?;
    file.take(most as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(fail)?;
    if bytes.len() > most {
        return Err(format!("{name}: it has more than {most} bytes"));
    }
    Ok(bytes)
}
