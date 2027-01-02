//! The tables that a block can bring beside those of the project: its sounds, its animation
//! states, its figure map and its camera rigs. Each sits at the top of the block's folder, under the
//! name of [`kepler_blocks::TABLES`], and its paths are relative to that folder. The engine reads one table of
//! each, so the project joins them, and a name that two of them define is a problem that names
//! both files: neither wins without a word.

use crate::file::read_toml;
use crate::{Problem, paths};
use kepler_content::{Entry, Files};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The table of this name in a block's folder, if it has one. A link is a problem.
pub(crate) fn of_block(
    files: &dyn Files,
    folder: &Path,
    block: &Path,
    name: &str,
    problems: &mut Vec<Problem>,
) -> Option<PathBuf> {
    let path = block.join(name);
    match files.entry(&folder.join(&path)) {
        Ok(Entry::File) => Some(path),
        // `read_toml` says what is wrong with it.
        Ok(Entry::Link | Entry::Folder | Entry::Other) => {
            let shown = paths::shown(&path);
            if let Err(problem) = read_toml::<toml::Table>(files, folder, &shown) {
                problems.push(problem);
            }
            None
        }
        Err(_) => None,
    }
}

/// Joins the tables at `sources`, in their order, as one text of the same form. `list` is the key
/// of the entries, such as `sound`, `name` gives the name of an entry, and `file` is the key of a
/// path in an entry beside the table, if there is one: the joined table has it relative to the
/// project. Each other key at the top may come from one table only.
pub(crate) fn join(
    files: &dyn Files,
    folder: &Path,
    sources: &[PathBuf],
    list: &str,
    name: fn(&toml::Table) -> Option<String>,
    file: Option<&str>,
    problems: &mut Vec<Problem>,
) -> Option<String> {
    let mut joined = toml::Table::new();
    let mut entries = vec![];
    // Where each name and key at the top comes from.
    let mut named: BTreeMap<String, String> = BTreeMap::new();
    let mut keys: BTreeMap<String, String> = BTreeMap::new();
    let mut any = false;
    for source in sources {
        let shown = paths::shown(source);
        let table: toml::Table = match read_toml(files, folder, &shown) {
            Ok(table) => table,
            Err(problem) => {
                problems.push(problem);
                continue;
            }
        };
        any = true;
        let mut add = |field: String, message: String| {
            problems.push(Problem {
                file: shown.clone(),
                field,
                message,
            });
        };
        let also =
            |what: String, other: &str| format!("{what} is also in {other}: rename one of them");
        let mut here = BTreeMap::new();
        for (key, value) in table {
            if key != list {
                match keys.get(&key) {
                    Some(other) => add(key.clone(), also(format!("`{key}`"), other)),
                    None => drop(keys.insert(key.clone(), shown.clone())),
                }
                joined.entry(key).or_insert(value);
                continue;
            }
            // Said here, against its own file: the entries of another table would take its place.
            let toml::Value::Array(items) = value else {
                let what = value.type_str();
                add(key, format!("is a {what}, but must be a list: [[{list}]]"));
                continue;
            };
            for (i, mut item) in items.into_iter().enumerate() {
                if let Some(entry) = item.as_table_mut() {
                    if let Some(entry_name) = name(entry) {
                        // Two in one table are for the reader of the table to refuse.
                        match named.get(&entry_name) {
                            Some(other) => {
                                add(format!("{list}[{i}]"), also(entry_name.clone(), other));
                            }
                            None => drop(here.insert(entry_name, shown.clone())),
                        }
                    }
                    if let Some(key) = file
                        && let Some(toml::Value::String(path)) = entry.get_mut(key)
                    {
                        if !paths::is_plain(path) {
                            add(
                                format!("{list}[{i}].{key}"),
                                format!(
                                    "{path:?} must be a path beside the table, relative, with / \
                                     and without . or .."
                                ),
                            );
                        }
                        let beside = source.parent().unwrap_or(Path::new(""));
                        *path = paths::shown(&beside.join(&*path));
                    }
                }
                entries.push(item);
            }
        }
        named.extend(here);
    }
    if !any {
        return None;
    }
    if !entries.is_empty() {
        joined.insert(list.into(), toml::Value::Array(entries));
    }
    Some(joined.to_string())
}

/// A sound by its tag, and its effect if it has one.
pub(crate) fn sound_name(entry: &toml::Table) -> Option<String> {
    let tag = entry.get("tag")?.as_str()?;
    Some(match entry.get("effect").and_then(toml::Value::as_str) {
        Some(effect) => format!("the sound of {tag} for {effect}"),
        None => format!("the sound of {tag}"),
    })
}

pub(crate) fn state_name(entry: &toml::Table) -> Option<String> {
    let name = entry.get("name")?.as_str()?;
    Some(format!("the state {name}"))
}
