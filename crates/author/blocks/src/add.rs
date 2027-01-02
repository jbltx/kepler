//! What a block changes in a game.

use std::collections::{BTreeMap, BTreeSet};

use kepler_content::{Document, Format, Kind, MAX_TEXT, Report, Value, check};
use kepler_protocol::{Path, Place, edit::Change};
use serde_json::json;

use crate::game::hash;
use crate::origin::keep;
use crate::project::{self, BLOCKS, Entry, PROJECT};
use crate::{Block, Game, Holder, Insert, Needs, Origin, Refused, insert};

/// What a game decides about a new block.
#[derive(Clone, Debug, Default)]
pub struct Targets {
    /// The controller that gets the entries of the block. Not needed if there is only one.
    pub controller: Option<String>,
    /// The same for the scene.
    pub scene: Option<String>,
    /// Files of the block that the game doesn't take, for example because it registers the same
    /// tags. An update never touches a file of the game at such a path.
    pub without: BTreeSet<String>,
}

/// One change to a game.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// A file with this text, a new one or in place of the old one.
    File { path: Path, text: String },
    /// The same for a file of [`BINARY`](crate::BINARY), with these bytes.
    Bytes { path: Path, bytes: Vec<u8> },
    /// No such file anymore.
    Remove { path: Path },
    /// A change inside a document, as the hub takes it.
    Value(Change),
}

/// What to do to add or update a block. Nothing happened yet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// In this order.
    pub edits: Vec<Edit>,
    /// The same as whole files: each one that changes, with its new text. `None` if it goes away.
    pub texts: BTreeMap<String, Option<String>>,
    /// The same for the files of [`BINARY`](crate::BINARY).
    pub bytes: BTreeMap<String, Option<Vec<u8>>>,
}

impl Plan {
    /// Plans new texts and bytes of whole files, and makes the change in `game`.
    pub(crate) fn of_files(
        texts: BTreeMap<String, Option<String>>,
        bytes: BTreeMap<String, Option<Vec<u8>>>,
        game: &mut Game,
    ) -> Result<Self, Refused> {
        let mut problems = vec![];
        let mut edits = vec![];
        // First what goes away: a new file can have its name in other letters.
        let (gone, new): (Vec<_>, Vec<_>) = texts.iter().partition(|(_, text)| text.is_none());
        for (file, text) in gone.into_iter().chain(new) {
            // The path of a copy is longer than that in the block.
            let path = match Path::parse(file) {
                Ok(path) => path,
                Err(why) => {
                    problems.push(why.to_string());
                    continue;
                }
            };
            let Some(text) = text else {
                game.names.remove(file);
                game.files.remove(file);
                edits.push(Edit::Remove { path });
                continue;
            };
            // The game could write it, but never read it again.
            if text.len() > MAX_TEXT {
                problems.push(format!("{file}: it would have more than {MAX_TEXT} bytes"));
                continue;
            }
            if !game.files.contains_key(file)
                && let Err(why) = game.names.add(file)
            {
                problems.push(why);
                continue;
            }
            game.files.insert(file.clone(), text.clone());
            edits.push(Edit::File {
                path,
                text: text.clone(),
            });
        }
        let (gone, new): (Vec<_>, Vec<_>) = bytes.iter().partition(|(_, bytes)| bytes.is_none());
        for (file, new) in gone.into_iter().chain(new) {
            let path = match Path::parse(file) {
                Ok(path) => path,
                Err(why) => {
                    problems.push(why.to_string());
                    continue;
                }
            };
            let Some(new) = new else {
                game.names.remove(file);
                game.hashes.remove(file);
                game.bytes.remove(file);
                edits.push(Edit::Remove { path });
                continue;
            };
            if !game.hashes.contains_key(file)
                && let Err(why) = game.names.add(file)
            {
                problems.push(why);
                continue;
            }
            game.hashes.insert(file.clone(), Some(hash(new)));
            game.bytes.insert(file.clone(), new.clone());
            edits.push(Edit::Bytes {
                path,
                bytes: new.clone(),
            });
        }
        problems.extend(game.too_many());
        Refused::unless(
            problems,
            Self {
                edits,
                texts,
                bytes,
            },
        )
    }
}

/// Plans to add a block to a game. It touches no files.
///
/// The files of the block come to the same path in the game. A copy of the whole block goes to
/// `blocks/<name>/`, for an update to compare with, and because `KB.md` is there. `origin` is where it
/// comes from. Then each entry of `insert` goes to the end of its list.
///
/// # Errors
/// If a file is already there, the game lacks a name that the block needs, it isn't clear which
/// document gets an entry, or the documents don't fit together afterwards. It says all that it finds.
pub fn add(block: &Block, game: &Game, origin: &Origin, into: &Targets) -> Result<Plan, Refused> {
    let block = &game.formed(block)?;
    let name = &block.manifest.name;
    let kept = format!("{}/{name}/", game.origins());
    if game.files.keys().any(|file| file.starts_with(&kept)) {
        let how = format!("Use `kepler block update {name}`");
        return Err(Refused::one(format!(
            "the game already has `{name}`. {how}"
        )));
    }
    // A project plays the block in its own folder, with `block.toml` and all.
    let project = game.is_project();
    let into_folder = |file: &str| match project {
        true => format!("{BLOCKS}/{name}/{file}"),
        false => file.to_owned(),
    };
    let before = game.reports();
    let mut problems = missing(&block.manifest.needs, &before);

    let has = |file: &String| {
        block.added().any(|(name, _)| name == file) || block.bytes.contains_key(file)
    };
    let unknown = into.without.iter().filter(|file| !has(file));
    problems.extend(unknown.map(|file| format!("`{name}` has no file {file:?}")));
    let own: Vec<_> = match project {
        true => block
            .files
            .iter()
            .map(|(f, t)| (f.as_str(), t.as_str()))
            .collect(),
        false => block.added().collect(),
    };
    let own = own
        .into_iter()
        .filter(|(file, _)| !into.without.contains(*file));
    let own: Vec<_> = own.map(|(file, text)| (file, text.to_owned())).collect();
    let own_bytes = block.added_bytes();
    let own_bytes = own_bytes.filter(|(file, _)| !into.without.contains(*file));
    let own_bytes: Vec<_> = own_bytes
        .map(|(file, bytes)| (file, bytes.to_owned()))
        .collect();
    let mut project_toml = None;
    if project {
        let files = own.iter().map(|(file, _)| *file);
        let files = files.chain(own_bytes.iter().map(|(file, _)| *file));
        let entry = Entry::of(&block.manifest, files)?;
        let text = project::with_block(&game.files[PROJECT], name, &entry)?;
        project_toml = Some((PROJECT.to_owned(), Some(text)));
    }
    let own = own
        .into_iter()
        .map(|(file, text)| (into_folder(file), text));
    let own_bytes = own_bytes.into_iter();
    let own_bytes = own_bytes.map(|(file, bytes)| (into_folder(file), bytes));
    let (copy, copy_bytes) = keep(block, origin, &into.without, game);
    let mut names = game.names.clone();
    let mut texts = BTreeMap::new();
    for (file, text) in own.chain(copy) {
        match names.add(&file) {
            Ok(()) => drop(texts.insert(file, Some(text))),
            Err(why) => problems.push(why),
        }
    }
    texts.extend(project_toml);
    let mut bytes = BTreeMap::new();
    for (file, new) in own_bytes.chain(copy_bytes) {
        match names.add(&file) {
            Ok(()) => drop(bytes.insert(file, Some(new))),
            Err(why) => problems.push(why),
        }
    }
    let mut after = game.clone();
    let mut plan = Plan::of_files(texts, bytes, &mut after).unwrap_or_else(|Refused(more)| {
        problems.extend(more);
        Plan::default()
    });
    for (i, entry) in block.manifest.inserts.iter().enumerate() {
        match put(entry, &before, &mut after, into) {
            Ok(None) => {}
            Ok(Some((change, file))) => {
                let text = after.files[&file].clone();
                plan.texts.insert(file, Some(text));
                plan.edits.push(Edit::Value(change));
            }
            Err(why) => problems.push(format!("insert[{i}]: {why}")),
        }
    }
    Refused::unless(problems, ())?;
    check_whole(game, &after, "with this block")?;
    Ok(plan)
}

/// Whether the documents of a changed game still fit together. What was wrong before isn't the fault
/// of the change.
pub(crate) fn check_whole(before: &Game, after: &Game, when: &str) -> Result<(), Refused> {
    let known = before.load();
    if known.more {
        let why = "the game has too many problems to see new ones. Solve them first";
        return Err(Refused::one(why));
    }
    let new = after.load().problems.into_iter();
    let new = new.filter(|problem| !known.problems.contains(problem));
    Refused::unless(new.map(|p| format!("{when}: {p}")).collect(), ())
}

/// What the block needs and the game doesn't have.
pub(crate) fn missing(needs: &Needs, reports: &[Report]) -> Vec<String> {
    let documents = || reports.iter().flat_map(|report| &report.documents);
    let of = |kind: Kind| documents().filter(move |document| document.kind == kind);
    let inside = |kind: Kind, list: &'static str, key: &'static str| {
        let items = of(kind).filter_map(move |document| list_of(document, list));
        let names = items.flatten().filter_map(move |item| match item {
            Value::Text(name) => Some(name.as_str()),
            item => item.as_map()?.get(key)?.as_text(),
        });
        names.collect::<Vec<_>>()
    };
    let attributes = inside(Kind::AttributeSet, "attributes", "name");
    let tags = inside(Kind::GameplayTag, "tags", "tag");
    let actions: Vec<_> = of(Kind::InputAction).filter_map(Document::name).collect();
    // `State.Dead` is there if `State.Dead.Forever` is.
    let has_tag = |tag: &str| {
        let below = |t: &&str| {
            t.strip_prefix(tag)
                .is_some_and(|rest| rest.starts_with('.'))
        };
        tags.contains(&tag) || tags.iter().any(below)
    };
    let mut problems = vec![];
    let mut say = |what: &str, name: &String| {
        problems.push(format!(
            "the block needs the {what} {name:?}, and the game has none"
        ));
    };
    for name in needs
        .attributes
        .iter()
        .filter(|n| !attributes.contains(&n.as_str()))
    {
        say("attribute", name);
    }
    for name in needs.tags.iter().filter(|name| !has_tag(name)) {
        say("tag", name);
    }
    for name in needs
        .input_actions
        .iter()
        .filter(|n| !actions.contains(&n.as_str()))
    {
        say("input action", name);
    }
    problems
}

fn list_of<'d>(document: &'d Document, list: &str) -> Option<&'d [Value]> {
    document.value.as_map()?.get(list)?.as_list()
}

/// Puts one entry into the game. Returns the change and its file, or nothing if a text is already
/// in the list. `before` finds the document: it doesn't move, because a block only adds.
fn put(
    entry: &Insert,
    before: &[Report],
    game: &mut Game,
    into: &Targets,
) -> Result<Option<(Change, String)>, String> {
    let document = holder(entry.into, before, into)?;
    let (file, index) = (&document.source, document.index);
    let format = Format::of(file).unwrap_or(Format::Yaml);
    let old = check(file, &game.files[file], format);
    if !old.is_valid() {
        return Err(format!("{file} has problems. Solve them first"));
    }
    let of_index = |report: &Report| {
        let mut documents = report.documents.iter();
        documents.find(|d| d.index == index).cloned()
    };
    let place = format!("`{}` of {file}", entry.list);
    let by_hand = || format!("can't edit {place}. Add the entry by hand");
    let old = of_index(&old).ok_or_else(by_hand)?;
    let items = list_of(&old, &entry.list);
    if let Some(text) = entry.value.as_str()
        && items.is_some_and(|items| items.iter().any(|item| item.as_text() == Some(text)))
    {
        return Ok(None);
    }

    let text = insert::insert(&game.files[file], index, &entry.list, &entry.value);
    let text = text.ok_or_else(by_hand)?;
    let report = check(file, &text, format);
    if let Some(problem) = report.problems.first() {
        return Err(format!("the entry doesn't fit into {place}: {problem}"));
    }
    // The text changed only as it should: one more entry at the end, and nothing else.
    let new = of_index(&report).ok_or_else(by_hand)?;
    if !has_one_more(&old, &new, &entry.list) {
        return Err(by_hand());
    }

    let several = before.iter().flat_map(|report| &report.documents);
    let several = several.filter(|d| d.source == *file).count() > 1;
    let start = if several {
        format!("/{index}")
    } else {
        String::new()
    };
    let path = |end: &str| {
        let path = Path::parse(&format!("{file}#{start}/{}{end}", entry.list));
        path.map_err(|why| why.to_string())
    };
    let data = |value| serde_json::from_value(value).map_err(|e| e.to_string());
    let value = json!(entry.value);
    let change = if items.is_some() {
        let path = Place::try_from(path("/-")?).map_err(|why| why.to_string())?;
        let value = data(value)?;
        Change::Insert { path, value }
    } else {
        let (path, value) = (path("")?, data(json!([value]))?);
        Change::Set { path, value }
    };
    let file = file.clone();
    game.files.insert(file.clone(), text);
    Ok(Some((change, file)))
}

/// The document that the caller named, or the only one.
fn holder<'r>(
    holder: Holder,
    reports: &'r [Report],
    into: &Targets,
) -> Result<&'r Document, String> {
    let what = holder.name();
    let documents = reports.iter().flat_map(|report| &report.documents);
    let all: Vec<_> = documents.filter(|d| d.kind == holder.kind()).collect();
    let wanted = match holder {
        Holder::Controller => &into.controller,
        Holder::Scene => &into.scene,
    };
    let names: Vec<_> = all.iter().filter_map(|d| d.name()).collect();
    let names = names.join(", ");
    match (wanted, &all[..]) {
        (_, []) if !reports.iter().all(Report::is_valid) => {
            Err(format!("the game has no {what} that can be read"))
        }
        (_, []) => Err(format!("the game has no {what}")),
        (Some(name), all) => {
            let found = all.iter().find(|d| d.name() == Some(name));
            let found = found.copied();
            found.ok_or_else(|| format!("the game has no {what} {name:?}. It has: {names}"))
        }
        (None, [_]) if !reports.iter().all(Report::is_valid) => Err(format!(
            "which {what} gets it? Some documents can't be read, so there can be others than {names}"
        )),
        (None, [one]) => Ok(one),
        (None, _) => Err(format!("which {what} gets it? The game has: {names}")),
    }
}

fn has_one_more(old: &Document, new: &Document, list: &str) -> bool {
    let (Some(before), Some(after)) = (old.value.as_map(), new.value.as_map()) else {
        return false;
    };
    let others_are_same = before
        .iter()
        .all(|(key, value)| key == list || after.get(key) == Some(value))
        && after.iter().all(|(key, _)| key == list || before.has(key));
    let items = list_of(old, list).unwrap_or_default();
    let is_longer = list_of(new, list)
        .is_some_and(|new| new.len() == items.len() + 1 && new.starts_with(items));
    others_are_same && is_longer
}
