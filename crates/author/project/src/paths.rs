//! The paths that a project names. Each stays inside the project: relative, without `..`, and
//! without a symbolic link on the way, which could lead out of it.

use crate::Problems;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    File,
    Folder,
    Any,
}

pub(crate) fn file(
    root: &Path,
    path: &str,
    field: &str,
    problems: &mut Problems,
) -> Option<PathBuf> {
    find(root, path, field, Want::File, problems)
}

pub(crate) fn folder(
    root: &Path,
    path: &str,
    field: &str,
    problems: &mut Problems,
) -> Option<PathBuf> {
    find(root, path, field, Want::Folder, problems)
}

pub(crate) fn any(
    root: &Path,
    path: &str,
    field: &str,
    problems: &mut Problems,
) -> Option<PathBuf> {
    find(root, path, field, Want::Any, problems)
}

/// A relative path as messages show it, with `/` in between.
pub(crate) fn shown(path: &Path) -> String {
    let parts: Vec<_> = path.iter().map(|p| p.to_string_lossy()).collect();
    parts.join("/")
}

fn find(
    root: &Path,
    text: &str,
    field: &str,
    want: Want,
    problems: &mut Problems,
) -> Option<PathBuf> {
    let path = Path::new(text);
    if text.is_empty()
        || text.contains('\\')
        || !path.components().all(|c| matches!(c, Component::Normal(_)))
    {
        let rule = "must be a path inside the project, relative, with / and without . or ..";
        problems.add(field, format!("{text:?} {rule}"));
        return None;
    }
    let mut at = root.to_path_buf();
    for part in path {
        at.push(part);
        match at.symlink_metadata() {
            Ok(meta) if meta.file_type().is_symlink() => {
                problems.add(field, format!("{text} goes through a symbolic link"));
                return None;
            }
            Ok(_) => {}
            Err(_) => {
                problems.add(field, format!("{text} isn't there"));
                return None;
            }
        }
    }
    let is_dir = at.is_dir();
    let wrong = match want {
        Want::File if is_dir => Some("is a folder, not a file"),
        Want::Folder if !is_dir => Some("is a file, not a folder"),
        _ => None,
    };
    if let Some(wrong) = wrong {
        problems.add(field, format!("{text} {wrong}"));
        return None;
    }
    Some(path.to_path_buf())
}
