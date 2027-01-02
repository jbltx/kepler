//! A block in a project: its folder `blocks/<name>/` and its entry in `project.toml`.
//!
//! The project plays the copy in `blocks/<name>/`, and may change it. The block as it came stays in
//! `blocks/.origin/<name>/`, with `origin.json`, for an update to compare with. Nothing plays that one.

use std::collections::BTreeMap;

use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, Value};

use crate::update::{Merged, Sides, three_way};
use crate::{Block, Conflict, Game, Kept, Manifest, NotUpdated, Refused, Side};

/// The file that makes a folder a project.
pub(crate) const PROJECT: &str = "project.toml";
/// Where the blocks of a project are.
pub(crate) const BLOCKS: &str = "blocks";
/// Where a project keeps each block as it came.
pub(crate) const ORIGINS: &str = "blocks/.origin";

/// What `project.toml` says about one block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Whether it has documents in `entities/`, and in `input/`.
    pub documents: bool,
    pub input: bool,
    /// The names of its systems, in the order of its `block.toml`.
    pub systems: Vec<String>,
    /// The `Cargo.toml` of its crate, by its path in the project.
    pub code: Option<String>,
}

impl Entry {
    /// For a block whose files in the project are these, by their path in the block.
    ///
    /// # Errors
    /// If its systems are in several crates, or the copy lacks the `Cargo.toml` of their crate,
    /// which `code` would name.
    pub(crate) fn of<'f>(
        manifest: &Manifest,
        files: impl IntoIterator<Item = &'f str> + Clone,
    ) -> Result<Self, Refused> {
        let entry = Self::listed(manifest, files.clone())?;
        let name = &manifest.name;
        let prefix = format!("{BLOCKS}/{name}/");
        if let Some(code) = &entry.code
            && let Some(file) = code.strip_prefix(&prefix)
            && !files.into_iter().any(|there| there == file)
        {
            return Err(Refused::one(format!(
                "{code}: {PROJECT} names it as the code of `{name}`, and the copy wouldn't have \
                 it. Keep it in {BLOCKS}/{name}/: don't leave it out with --without"
            )));
        }
        Ok(entry)
    }

    /// As [`Entry::of`], for the block as it came: its `code` was there then.
    fn listed<'f>(
        manifest: &Manifest,
        files: impl IntoIterator<Item = &'f str>,
    ) -> Result<Self, Refused> {
        let name = &manifest.name;
        let mut entry = Self::default();
        for file in files {
            entry.documents |= file.starts_with("entities/");
            entry.input |= file.starts_with("input/");
        }
        let systems = &manifest.systems;
        entry.systems = systems.iter().map(|system| system.name.clone()).collect();
        let mut crates: Vec<_> = systems.iter().map(|system| &system.krate).collect();
        crates.dedup();
        match crates[..] {
            [] => {}
            [one] => entry.code = Some(format!("{BLOCKS}/{name}/systems/{one}/Cargo.toml")),
            _ => {
                return Err(Refused::one(format!(
                    "{BLOCKS}/{name}/block.toml: its systems are in {} crates, and a project takes \
                     one crate of each block. Join them in one crate first",
                    crates.len()
                )));
            }
        }
        Ok(entry)
    }
}

/// The folders of documents that `project.toml` names, in `documents` and `input`. Those that
/// aren't lists of texts are for the project's loader to report.
pub(crate) fn folders(text: &str) -> Vec<String> {
    let Ok(table) = text.parse::<toml::Table>() else {
        return vec![];
    };
    let lists = ["documents", "input"].map(|key| table.get(key).and_then(toml::Value::as_array));
    let names = lists.into_iter().flatten().flatten();
    let names = names.filter_map(toml::Value::as_str).map(str::to_owned);
    names.collect()
}

/// `project.toml` with a new block in it: its folders of documents, its systems at the end of
/// `tick`, and its `[[blocks]]` entry after the others.
///
/// # Errors
/// If the file isn't TOML, or a key has another form than a project's, or the block is there.
pub(crate) fn with_block(text: &str, name: &str, entry: &Entry) -> Result<String, Refused> {
    let mut project = parse(text)?;
    if entries(&project)?.iter().any(|table| is_named(table, name)) {
        return Err(Refused::one(format!(
            "{PROJECT}: blocks: the project already has a block `{name}`. Use `kepler block \
             update {name}`"
        )));
    }
    let folder = format!("{BLOCKS}/{name}");
    let mut problems = vec![];
    for (has, key, below) in [
        (entry.documents, "documents", "entities"),
        (entry.input, "input", "input"),
    ] {
        if has && let Err(why) = push(&mut project, key, &format!("{folder}/{below}")) {
            problems.push(why);
        }
    }
    for system in &entry.systems {
        if let Err(why) = push(&mut project, "tick", &format!("{name}/{system}")) {
            problems.push(why);
        }
    }
    Refused::unless(problems, ())?;

    let mut table = Table::new();
    table.insert("name", toml_edit::value(name));
    table.insert("path", toml_edit::value(&folder));
    if let Some(code) = &entry.code {
        table.insert("code", toml_edit::value(code));
        table.insert("systems", toml_edit::value(list(&entry.systems)));
    }
    let all = project
        .entry("blocks")
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()));
    let Some(all) = all.as_array_of_tables_mut() else {
        return Err(wrong("blocks", "a list of [[blocks]]"));
    };
    // Right after the last one, and not at the end of the file.
    if let Some(last) = all.iter().filter_map(Table::position).max() {
        table.set_position(Some(last));
    }
    table.decor_mut().set_prefix("\n");
    all.push(table);
    Ok(project.to_string())
}

/// `project.toml` after an update of a block, from what `old` and `entry` say before and after it.
/// The systems that the new version has and the entry lacks come into it and at the end of `tick`,
/// those that it lacks go. A folder of documents that the copy has now comes into its list, and one
/// that it has no more leaves it. The `code` that the block had becomes that of the new version.
/// What the project wrote itself stays.
///
/// # Errors
/// As [`with_block`], or if the project has no entry for the block. A conflict if the project
/// changed the `code` of the block and the new version has another one.
pub(crate) fn with_update(
    text: &str,
    name: &str,
    old: &Entry,
    entry: &Entry,
) -> Result<String, NotUpdated> {
    let mut project = parse(text)?;
    let folder = format!("{BLOCKS}/{name}");
    let tables = entries(&project)?;
    let Some(table) = tables.iter().find(|table| is_named(table, name)) else {
        return Err(Refused::one(format!(
            "{PROJECT}: blocks: the project has no block `{name}`. Add it to [[blocks]] with \
             path = \"{folder}\", or remove {ORIGINS}/{name}/"
        ))
        .into());
    };
    let names = |key: &str| {
        let list = table.get(key).and_then(Item::as_array);
        let names = list.into_iter().flatten().filter_map(Value::as_str);
        names.map(str::to_owned).collect::<Vec<_>>()
    };
    let listed = names("systems");
    let gone: Vec<_> = listed
        .iter()
        .filter(|s| !entry.systems.contains(s))
        .collect();
    let new: Vec<_> = entry
        .systems
        .iter()
        .filter(|s| !listed.contains(s))
        .collect();
    let code = table.get("code").and_then(Item::as_value);
    // Without a comment beside it.
    let written = code.map(|code| {
        let mut code = code.clone();
        code.decor_mut().clear();
        code.to_string()
    });
    let code = code.map(|code| code.as_str().map(str::to_owned));
    // The project's own `code`, if it isn't the one that the tool wrote.
    let own = match &code {
        None => old.code.is_some(),
        Some(code) => *code != old.code,
    };
    let wanted = entry.code.as_deref();
    // It stays if the new version has the same path as the old one.
    if own && old.code != entry.code && written.as_deref() != wanted.map(quoted).as_deref() {
        let mine = written.map_or_else(|| "no code".into(), |code| format!("code = {code}"));
        let line = text.find(&mine).map(|at| text[..at].lines().count() + 1);
        let theirs = wanted.map_or_else(
            || "no code".into(),
            |code| format!("code = {}", quoted(code)),
        );
        return Err(NotUpdated::Conflicts(vec![Conflict {
            file: PROJECT.into(),
            line,
            mine: Some(format!("{mine}\n")),
            theirs: Some(format!("{theirs}\n")),
            bytes: false,
        }]));
    }
    let mut problems = vec![];
    for (had, has, key, below) in [
        (old.documents, entry.documents, "documents", "entities"),
        (old.input, entry.input, "input", "input"),
    ] {
        let path = format!("{folder}/{below}");
        if has && let Err(why) = push(&mut project, key, &path) {
            problems.push(why);
        }
        let list = project.get_mut(key).and_then(Item::as_array_mut);
        if had
            && !has
            && let Some(list) = list
        {
            remove(list, &path);
        }
    }
    for system in &new {
        if let Err(why) = push(&mut project, "tick", &format!("{name}/{system}")) {
            problems.push(why);
        }
    }
    if let Some(tick) = project.get_mut("tick").and_then(Item::as_array_mut) {
        tick.retain(|value| {
            let full = value.as_str().unwrap_or_default();
            !gone.iter().any(|system| full == format!("{name}/{system}"))
        });
    }
    Refused::unless(problems, ())?;
    let tables = project
        .get_mut("blocks")
        .and_then(Item::as_array_of_tables_mut);
    let table = tables.and_then(|all| all.iter_mut().find(|table| is_named(table, name)));
    let Some(table) = table else {
        return Err(wrong("blocks", "a list of [[blocks]]").into());
    };
    if !gone.is_empty() || !new.is_empty() {
        if entry.systems.is_empty() {
            table.remove("systems");
        } else {
            table.insert("systems", toml_edit::value(list(&entry.systems)));
        }
    }
    if !own && code.flatten().as_deref() != wanted {
        match wanted {
            Some(wanted) => {
                // A comment beside the path stays.
                let mut value = Value::from(wanted);
                if let Some(was) = table.get("code").and_then(Item::as_value) {
                    *value.decor_mut() = was.decor().clone();
                }
                drop(table.insert("code", Item::Value(value)));
            }
            None => drop(table.remove("code")),
        }
    }
    Ok(project.to_string())
}

/// Takes a text out of a list. A comment before it, which [`push`] can put there, stays on its
/// line.
fn remove(list: &mut Array, text: &str) {
    let Some(at) = list.iter().position(|value| value.as_str() == Some(text)) else {
        return;
    };
    let prefix = list
        .get(at)
        .and_then(|value| value.decor().prefix()?.as_str());
    let comment = prefix.and_then(|prefix| Some(&prefix[..prefix.rfind('\n')?]));
    let comment = comment.unwrap_or_default().to_owned();
    list.remove(at);
    if comment.is_empty() {
        return;
    }
    match list.get_mut(at) {
        Some(next) => {
            let rest = next.decor().prefix().and_then(|p| p.as_str());
            let rest = rest.unwrap_or_default();
            let line = if rest.contains('\n') { "" } else { "\n   " };
            let prefix = format!("{comment}{line}{rest}");
            next.decor_mut().set_prefix(prefix);
        }
        None => {
            let rest = list.trailing().as_str().unwrap_or_default();
            let line = if rest.contains('\n') { "" } else { "\n" };
            let trailing = format!("{comment}{line}{rest}");
            list.set_trailing(trailing);
        }
    }
}

/// A text as TOML writes it.
fn quoted(text: &str) -> String {
    Value::from(text).to_string().trim().to_owned()
}

fn parse(text: &str) -> Result<DocumentMut, Refused> {
    text.parse().map_err(|why: toml_edit::TomlError| {
        let why = why.message().to_owned();
        Refused::one(format!("{PROJECT}: it isn't TOML: {why}. Solve it first"))
    })
}

fn entries(project: &DocumentMut) -> Result<Vec<&Table>, Refused> {
    match project.get("blocks") {
        None => Ok(vec![]),
        Some(Item::ArrayOfTables(all)) => Ok(all.iter().collect()),
        Some(_) => Err(wrong("blocks", "a list of [[blocks]]")),
    }
}

fn is_named(table: &Table, name: &str) -> bool {
    table.get("name").and_then(Item::as_str) == Some(name)
}

fn wrong(key: &str, form: &str) -> Refused {
    Refused::one(format!(
        "{PROJECT}: `{key}` has to be {form}. Solve it first"
    ))
}

fn list(names: &[String]) -> Array {
    names.iter().map(String::as_str).collect()
}

/// Puts a text at the end of a list at the top of the file, as the others are written, unless it is
/// there.
fn push(project: &mut DocumentMut, key: &str, text: &str) -> Result<(), String> {
    let item = project
        .entry(key)
        .or_insert_with(|| toml_edit::value(Array::new()));
    let Some(list) = item.as_array_mut() else {
        return Err(format!(
            "{PROJECT}: `{key}` has to be a list. Solve it first"
        ));
    };
    if list.iter().any(|value| value.as_str() == Some(text)) {
        return Ok(());
    }
    // A list with a line for each text gets a line more, and a comment after the last one stays
    // on its line.
    let last = list.iter().last();
    // Only the line break and the indentation: a comment before the last one is about that one.
    let prefix = last.and_then(|last| last.decor().prefix()?.as_str());
    let prefix = prefix.map(|p| p.rfind('\n').map_or(p, |end| &p[end..]));
    let space = if last.is_some() { " " } else { "" };
    let mut prefix = prefix.filter(|p| !p.is_empty()).unwrap_or(space).to_owned();
    let trailing = list.trailing().as_str().unwrap_or_default().to_owned();
    if last.is_some()
        && let Some(end) = trailing.rfind('\n')
    {
        let comment = &trailing[..end];
        // The comment would take the text in, on the same line.
        if !comment.is_empty() && !prefix.contains('\n') {
            prefix = "\n    ".into();
        }
        prefix = format!("{comment}{prefix}");
        list.set_trailing(&trailing[end..]);
    }
    let mut value = Value::from(text);
    value.decor_mut().set_prefix(prefix);
    list.push_formatted(value);
    Ok(())
}

/// Merges the old version of a block, the new one and the project's copy in `blocks/<name>/`, all
/// of its files, and says what changes in `project.toml`.
pub(crate) fn merge<'g>(
    new: &'g Block,
    old: &'g Kept,
    game: &'g Game,
    sides: &BTreeMap<String, Side>,
) -> Result<Merged, NotUpdated> {
    let name = &new.manifest.name;
    let folder = format!("{BLOCKS}/{name}/");
    let texts = |block: &'g Block| -> BTreeMap<&'g str, &'g str> {
        let files = block.files.iter();
        files
            .map(|(file, text)| (file.as_str(), text.as_str()))
            .collect()
    };
    let (before, after) = (texts(&old.block), texts(new));
    let old_bytes: BTreeMap<_, _> = old.block.added_bytes().collect();
    let new_bytes: BTreeMap<_, _> = new.added_bytes().collect();
    let of = Sides {
        name,
        without: &old.without,
        sides,
    };
    let mut merged = three_way(
        &of,
        [&before, &after],
        [&old_bytes, &new_bytes],
        |file| {
            game.files
                .get(&format!("{folder}{file}"))
                .map(String::as_str)
        },
        |file| game.hashes.get(&format!("{folder}{file}")).cloned(),
    )?;
    merged.texts = inside(&folder, std::mem::take(&mut merged.texts));
    merged.bytes = inside(&folder, std::mem::take(&mut merged.bytes));
    for file in &mut merged.kept {
        *file = format!("{folder}{file}");
    }

    // The copy as it will be: what the project has there, with the changes of the merge.
    let mut copy: BTreeMap<String, Option<&str>> = BTreeMap::new();
    let there = game
        .files
        .iter()
        .map(|(file, text)| (file, Some(text.as_str())));
    let there = there.chain(game.hashes.keys().map(|file| (file, Some(""))));
    for (file, text) in there.filter(|(file, _)| file.starts_with(&folder)) {
        copy.insert(file.clone(), text);
    }
    for (file, text) in &merged.texts {
        copy.insert(file.clone(), text.as_deref());
    }
    for (file, bytes) in &merged.bytes {
        copy.insert(file.clone(), bytes.as_ref().map(|_| ""));
    }
    let manifest = format!("{folder}{}", crate::block::MANIFEST);
    let Some(Some(text)) = copy.get(&manifest) else {
        let why = format!("{manifest}: with this update it isn't there. Take the new one");
        return Err(Refused::one(why).into());
    };
    let manifest = Manifest::parse(text).map_err(|Refused(all)| {
        let all = all
            .into_iter()
            .map(|why| format!("{folder}{why}: with this update"));
        Refused(all.collect())
    })?;
    if manifest.name != *name {
        let why = format!(
            "{folder}{}: name: the copy says `{}`, and {PROJECT} says `{name}`. Name it `{name}` \
             again",
            crate::block::MANIFEST,
            manifest.name
        );
        return Err(Refused::one(why).into());
    }
    let files = copy.iter().filter(|(_, text)| text.is_some());
    let files = files.filter_map(|(file, _)| file.strip_prefix(&folder));
    let entry = Entry::of(&manifest, files)?;
    let project = &game.files[PROJECT];
    let came = old.block.files.keys().chain(old.block.bytes.keys());
    let came = came.filter(|file| !old.without.contains(*file));
    let before = Entry::listed(&old.block.manifest, came.map(String::as_str))?;
    let text = with_update(project, name, &before, &entry)?;
    if text != *project {
        merged.texts.insert(PROJECT.into(), Some(text));
    }
    Ok(merged)
}

/// The same files, by their paths in the project.
fn inside<T>(folder: &str, files: BTreeMap<String, T>) -> BTreeMap<String, T> {
    let files = files.into_iter();
    files
        .map(|(file, value)| (format!("{folder}{file}"), value))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WALK: &str = "name = \"walk\"\ndocuments = []\ntick = [\n    \"walk/Walk\",\n    \
                        \"walk/Turn\", # the last\n]\n\n[[blocks]]\nname = \"walk\"\n\
                        path = \"blocks/walk\"\ncode = \"blocks/walk/systems/walk/Cargo.toml\"\n\
                        systems = [\"Walk\", \"Turn\"]\n";

    fn entry(systems: &[&str], code: bool) -> Entry {
        Entry {
            documents: true,
            input: true,
            systems: systems.iter().map(|s| (*s).to_owned()).collect(),
            code: code.then(|| "blocks/walk/systems/walk/Cargo.toml".into()),
        }
    }

    #[test]
    fn an_update_takes_the_systems_that_the_block_lost_out_of_the_tick() {
        let text = with_update(
            WALK,
            "walk",
            &entry(&["Walk", "Turn"], true),
            &entry(&["Walk", "Run"], true),
        )
        .unwrap();
        assert_eq!(
            text,
            "name = \"walk\"\ndocuments = [\"blocks/walk/entities\"]\ntick = [\n    \
             \"walk/Walk\", # the last\n    \"walk/Run\",\n]\ninput = [\"blocks/walk/input\"]\n\n\
             [[blocks]]\nname = \"walk\"\npath = \"blocks/walk\"\n\
             code = \"blocks/walk/systems/walk/Cargo.toml\"\nsystems = [\"Walk\", \"Run\"]\n"
        );
        let text = with_update(
            WALK,
            "walk",
            &entry(&["Walk", "Turn"], true),
            &entry(&[], false),
        )
        .unwrap();
        assert!(text.contains("tick = [ # the last\n]"), "{text}");
        assert!(
            !text.contains("code") && !text.contains("systems"),
            "{text}"
        );
    }

    #[test]
    fn a_project_toml_of_another_form_is_refused_with_its_key() {
        let cases = [
            ("name = ", "project.toml: it isn't TOML: "),
            (
                "tick = 1\n",
                "project.toml: `tick` has to be a list. Solve it first",
            ),
            (
                "blocks = 1\n",
                "project.toml: `blocks` has to be a list of [[blocks]]",
            ),
        ];
        for (text, why) in cases {
            let found = with_block(text, "walk", &entry(&["Walk"], true));
            let found = found.unwrap_err().to_string();
            assert!(found.starts_with(why), "{text}: {found}");
            let found = with_update(
                text,
                "walk",
                &entry(&["Walk"], true),
                &entry(&["Walk"], true),
            );
            assert!(found.is_err(), "{text}");
        }
    }

    #[test]
    fn systems_in_several_crates_are_refused() {
        let manifest = "name = \"two\"\nversion = \"1.0.0\"\nabout = \"Two.\"\nlicense = \"MIT\"\n\
                        adds = [\"systems/a/Cargo.toml\", \"systems/a/src/lib.rs\", \
                        \"systems/b/Cargo.toml\", \"systems/b/src/lib.rs\"]\n\n\
                        [[system]]\nname = \"A\"\ncrate = \"a\"\n\n\
                        [[system]]\nname = \"B\"\ncrate = \"b\"\n";
        let manifest = Manifest::parse(manifest).unwrap();
        let why = Entry::of(&manifest, []).unwrap_err().to_string();
        assert!(
            why.starts_with("blocks/two/block.toml: its systems are in 2 crates"),
            "{why}"
        );
    }
}
