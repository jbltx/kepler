//! A newer version of a block that the game has.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::add::{Plan, check_whole, missing};
use crate::game::hash;
use crate::manifest::is_binary;
use crate::merge::merge;
use crate::{Block, Game, Insert, Kept, Origin, Refused, Version};

/// Whose file it is if both sides changed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The game's.
    Mine,
    /// The new version's.
    Theirs,
}

/// What an update does. Nothing happened yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub from: Version,
    pub to: Version,
    /// Empty if the game has this version already.
    pub plan: Plan,
    /// The files of the block where the game keeps its own: with its changes, or because it had the
    /// file before the block did.
    pub kept: Vec<String>,
    /// Entries that the new version puts into controllers and scenes, and the old one didn't. An
    /// update leaves those documents alone: by now the entries belong to the game.
    pub inserts: Vec<Insert>,
}

/// A place that the game and the new version changed in different ways.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub file: String,
    /// In the game's file. `None` if the conflict is about the whole file.
    pub line: Option<usize>,
    /// `None` if it isn't there, or is too long to compare, or holds bytes.
    pub mine: Option<String>,
    pub theirs: Option<String>,
    /// Whether it is a file of [`BINARY`](crate::BINARY), which only a [`Side`] can settle.
    pub bytes: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotUpdated {
    Refused(Refused),
    /// Each of these files needs a [`Side`], or a change of the game that ends the conflict.
    Conflicts(Vec<Conflict>),
}

impl From<Refused> for NotUpdated {
    fn from(refused: Refused) -> Self {
        Self::Refused(refused)
    }
}

impl fmt::Display for NotUpdated {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(why) => why.fmt(f),
            Self::Conflicts(all) => write!(f, "{} conflicts", all.len()),
        }
    }
}

impl std::error::Error for NotUpdated {}

/// Plans to replace a block of the game with another version of it.
///
/// What the game changed since it got the block stays. Where the new version changed the same lines,
/// that is a conflict, and `sides` can say for a file whose version to take. A file that the game had
/// before the block did stays the game's, unless `sides` gives it to the block.
///
/// # Errors
/// If there are conflicts, or for the same reasons as [`add`](crate::add).
pub fn update(
    new: &Block,
    game: &Game,
    origin: &Origin,
    sides: &BTreeMap<String, Side>,
) -> Result<Update, NotUpdated> {
    let new = &game.formed(new)?;
    let name = &new.manifest.name;
    let old = game.kept(name)?;
    let (from, to) = (old.block.manifest.version, new.manifest.version);
    if to < from {
        let why = format!("the game has {from} of `{name}`, which is newer than {to}");
        return Err(Refused::one(why).into());
    }
    let mut done = Update {
        from,
        to,
        plan: Plan::default(),
        kept: vec![],
        inserts: vec![],
    };
    if old.block.files == new.files && old.block.bytes == new.bytes {
        return Ok(done);
    }

    let merged = if game.is_project() {
        crate::project::merge(new, &old, game, sides)?
    } else {
        merge_game(new, &old, game, sides)?
    };
    let Merged {
        mut texts,
        mut bytes,
        kept,
        without,
    } = merged;
    done.kept = kept;
    let (new_copy, new_copy_bytes) = crate::origin::keep(new, origin, &without, game);
    let copy = format!("{}/{name}/", game.origins());
    for file in game.files.keys().filter(|file| file.starts_with(&copy)) {
        if !new_copy.contains_key(file) {
            texts.insert(file.clone(), None);
        }
    }
    for (file, text) in new_copy {
        if game.files.get(&file) != Some(&text) {
            texts.insert(file, Some(text));
        }
    }
    for file in game.hashes.keys().filter(|file| file.starts_with(&copy)) {
        if !new_copy_bytes.contains_key(file) {
            bytes.insert(file.clone(), None);
        }
    }
    for (file, new) in new_copy_bytes {
        if game.bytes.get(&file) != Some(&new) {
            bytes.insert(file, Some(new));
        }
    }
    let mut whole = game.clone();
    done.plan = Plan::of_files(texts, bytes, &mut whole)?;
    let missing = missing(&new.manifest.needs, &whole.reports());
    Refused::unless(missing, ())?;
    check_whole(game, &whole, "with this update")?;
    let known = &old.block.manifest.inserts;
    let inserts = new.manifest.inserts.iter();
    done.inserts = inserts.filter(|i| !known.contains(i)).cloned().collect();
    Ok(done)
}

/// For a game that isn't a project: the files that the block adds are at the same path in it.
fn merge_game(
    new: &Block,
    old: &Kept,
    game: &Game,
    sides: &BTreeMap<String, Side>,
) -> Result<Merged, NotUpdated> {
    let before: BTreeMap<_, _> = old.block.added().collect();
    let after: BTreeMap<_, _> = new.added().collect();
    let old_bytes: BTreeMap<_, _> = old.block.added_bytes().collect();
    let new_bytes: BTreeMap<_, _> = new.added_bytes().collect();
    let sides = Sides {
        name: &new.manifest.name,
        without: &old.without,
        sides,
    };
    three_way(
        &sides,
        [&before, &after],
        [&old_bytes, &new_bytes],
        |file| game.files.get(file).map(String::as_str),
        |file| game.hashes.get(file).cloned(),
    )
}

/// Whose side each file takes, and what the game left out of the block.
pub(crate) struct Sides<'s> {
    pub name: &'s str,
    pub without: &'s BTreeSet<String>,
    pub sides: &'s BTreeMap<String, Side>,
}

/// What a three-way merge gives, by the paths of the files in the block.
pub(crate) struct Merged {
    /// Those of the game that change.
    pub texts: BTreeMap<String, Option<String>>,
    pub bytes: BTreeMap<String, Option<Vec<u8>>>,
    /// Where the game keeps its own.
    pub kept: Vec<String>,
    /// What the game leaves out of the block from now on.
    pub without: BTreeSet<String>,
}

/// Merges the old version of a block, the new one and the game's files. `mine` gives the text of
/// the game for a path in the block, and `mine_hash` the hash of a file of bytes.
pub(crate) fn three_way<'g>(
    sides: &Sides<'_>,
    [before, after]: [&BTreeMap<&str, &str>; 2],
    [old_bytes, new_bytes]: [&BTreeMap<&str, &[u8]>; 2],
    mine_text: impl Fn(&str) -> Option<&'g str>,
    mine_hash: impl Fn(&str) -> Option<Option<String>>,
) -> Result<Merged, NotUpdated> {
    let Sides {
        name,
        without: old_without,
        sides,
    } = *sides;
    let mut done_kept = vec![];
    let binaries: BTreeSet<_> = old_bytes.keys().chain(new_bytes.keys()).copied().collect();
    let mut files: BTreeSet<_> = before.keys().chain(after.keys()).copied().collect();
    files.extend(&binaries);
    if let Some(file) = sides.keys().find(|file| !files.contains(file.as_str())) {
        return Err(Refused::one(format!("`{name}` has no file {file:?}")).into());
    }
    if let Some(file) = sides.keys().find(|file| old_without.contains(*file)) {
        let why = format!("the game left out {file:?} of `{name}`, so an update doesn't touch it");
        return Err(Refused::one(why).into());
    }
    let mut without = old_without.clone();
    let mut texts = BTreeMap::new();
    let mut bytes = BTreeMap::new();
    let mut conflicts = vec![];
    for file in binaries {
        let side = sides.get(file);
        let (base, theirs) = (old_bytes.get(file).copied(), new_bytes.get(file).copied());
        let [base_hash, theirs_hash] = [base, theirs].map(|bytes| bytes.map(|b| Some(hash(b))));
        // `Some(None)` is a file too large to be one of a block.
        let mine = mine_hash(file);
        if base.is_none()
            && mine.is_some()
            && (mine == theirs_hash && side.is_none() || side == Some(&Side::Mine))
        {
            without.insert(file.into());
            done_kept.push(file.into());
            continue;
        }
        if mine == theirs_hash {
            continue;
        }
        if old_without.contains(file) {
            done_kept.push(file.into());
            continue;
        }
        let take_theirs = match side {
            _ if base_hash == theirs_hash => false,
            _ if base_hash == mine => true,
            Some(side) => *side == Side::Theirs,
            None => {
                conflicts.push(Conflict {
                    file: file.into(),
                    line: None,
                    mine: None,
                    theirs: None,
                    bytes: true,
                });
                continue;
            }
        };
        if take_theirs {
            bytes.insert(file.to_owned(), theirs.map(<[u8]>::to_vec));
        } else {
            done_kept.push(file.into());
        }
    }
    for file in files.into_iter().filter(|file| !is_binary(file)) {
        let (base, theirs) = (before.get(file).copied(), after.get(file).copied());
        let mine = mine_text(file);
        // The game had this file before the block did, so it stays the game's, also with the same text.
        // Otherwise the next version could change it.
        let side = sides.get(file);
        let same = mine == theirs && side.is_none();
        if base.is_none() && mine.is_some() && (same || side == Some(&Side::Mine)) {
            without.insert(file.into());
            done_kept.push(file.into());
            continue;
        }
        if mine == theirs {
            continue;
        }
        if old_without.contains(file) {
            done_kept.push(file.into());
            continue;
        }
        let result = match (side, base, mine, theirs) {
            _ if base == theirs => mine.map(str::to_owned),
            _ if base == mine => theirs.map(str::to_owned),
            (Some(Side::Mine), ..) => mine.map(str::to_owned),
            (Some(Side::Theirs), ..) => theirs.map(str::to_owned),
            (None, Some(base), Some(mine), Some(theirs)) => match merge(base, mine, theirs) {
                Ok(text) => Some(text),
                Err(clashes) => {
                    let whole = clashes.is_empty().then(|| Conflict {
                        file: file.into(),
                        line: None,
                        mine: None,
                        theirs: None,
                        bytes: false,
                    });
                    conflicts.extend(clashes.into_iter().map(|clash| Conflict {
                        file: file.into(),
                        line: Some(clash.line),
                        mine: Some(clash.mine),
                        theirs: Some(clash.theirs),
                        bytes: false,
                    }));
                    conflicts.extend(whole);
                    continue;
                }
            },
            (None, ..) => {
                conflicts.push(Conflict {
                    file: file.into(),
                    line: None,
                    mine: mine.map(str::to_owned),
                    theirs: theirs.map(str::to_owned),
                    bytes: false,
                });
                continue;
            }
        };
        if result.as_deref() != theirs {
            done_kept.push(file.into());
        }
        if result.as_deref() != mine {
            texts.insert(file.to_owned(), result);
        }
    }
    if !conflicts.is_empty() {
        return Err(NotUpdated::Conflicts(conflicts));
    }
    // A merge of two playtests can be no playtest, or of two `Cargo.toml` no TOML, and nothing else
    // would read it before it runs.
    let resources = texts
        .iter()
        .filter(|(file, _)| crate::manifest::is_allowed(file) && !file.starts_with("entities/"));
    let broken = resources.filter_map(|(file, text)| {
        let why = crate::block::check_resource(file, text.as_deref()?)?;
        let why = why
            .strip_prefix(&format!("{file}: "))
            .unwrap_or(&why)
            .to_owned();
        Some(format!("{file}: with this update {why}"))
    });
    Refused::unless(broken.collect(), ())?;

    Ok(Merged {
        texts,
        bytes,
        kept: done_kept,
        without,
    })
}
