//! The paths that a project names. Each stays inside the project: relative, without `..`, and
//! without a symbolic link on the way, which could lead out of it.

use crate::Problems;
use kepler_content::{Entry, Files};
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    File,
    Folder,
    Any,
}

pub(crate) fn file(
    files: &dyn Files,
    root: &Path,
    path: &str,
    field: &str,
    problems: &mut Problems,
) -> Option<PathBuf> {
    find(files, root, path, field, Want::File, problems)
}

pub(crate) fn folder(
    files: &dyn Files,
    root: &Path,
    path: &str,
    field: &str,
    problems: &mut Problems,
) -> Option<PathBuf> {
    find(files, root, path, field, Want::Folder, problems)
}

pub(crate) fn any(
    files: &dyn Files,
    root: &Path,
    path: &str,
    field: &str,
    problems: &mut Problems,
) -> Option<PathBuf> {
    find(files, root, path, field, Want::Any, problems)
}

/// A relative path as messages show it, with `/` in between.
pub(crate) fn shown(path: &Path) -> String {
    let parts: Vec<_> = path.iter().map(|p| p.to_string_lossy()).collect();
    parts.join("/")
}

/// Whether a path is relative, with `/`, and without `.` or `..`, so that it stays in the folder
/// that it is relative to.
pub(crate) fn is_plain(text: &str) -> bool {
    let path = Path::new(text);
    // `Path` drops a `.` inside a path, so the text itself is checked for it.
    !(text.is_empty()
        || text.contains('\\')
        || text.split('/').any(|part| part == "." || part == "..")
        || !path.components().all(|c| matches!(c, Component::Normal(_))))
}

fn find(
    files: &dyn Files,
    root: &Path,
    text: &str,
    field: &str,
    want: Want,
    problems: &mut Problems,
) -> Option<PathBuf> {
    let path = Path::new(text);
    if !is_plain(text) {
        let rule = "must be a path inside the project, relative, with / and without . or ..";
        problems.add(field, format!("{text:?} {rule}"));
        return None;
    }
    let mut at = root.to_path_buf();
    let mut last = None;
    for part in path {
        at.push(part);
        match files.entry(&at) {
            Ok(Entry::Link) => {
                problems.add(field, format!("{text} goes through a symbolic link"));
                return None;
            }
            Ok(entry) => last = Some(entry),
            Err(_) => {
                problems.add(field, format!("{text} isn't there"));
                return None;
            }
        }
    }
    let (is_dir, is_file) = (last == Some(Entry::Folder), last == Some(Entry::File));
    // A pipe or a socket is neither: whoever opens it could wait forever.
    let wrong = match want {
        _ if !is_dir && !is_file => Some("is neither a file nor a folder"),
        Want::File if is_dir => Some("is a folder, not a file"),
        Want::Folder if is_file => Some("is a file, not a folder"),
        // `Path` drops a trailing `/`, but opening `file/` fails: it names a folder.
        _ if is_file && text.ends_with('/') => Some("ends with /, but is a file"),
        _ => None,
    };
    if let Some(wrong) = wrong {
        problems.add(field, format!("{text} {wrong}"));
        return None;
    }
    Some(path.to_path_buf())
}
