//! Where a block of a game came from.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::game::KEPT;
use crate::{Block, Game, Refused};

/// The file next to the copy of a block in `blocks/<name>/`.
pub(crate) const ORIGIN: &str = "origin.json";

/// Where a block comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    /// The registry, as [`Registry::open`](crate::Registry::open) takes it.
    pub from: String,
    /// The commit, if the registry is a git repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Written {
    #[serde(flatten)]
    origin: Origin,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    without: BTreeSet<String>,
    /// Of all files of the copy. An update takes what differs from the copy for a change of the
    /// game, so a copy that somebody edited would give a wrong merge without a word.
    sha256: String,
}

/// The copy of a block in a game.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub block: Block,
    pub origin: Origin,
    /// The files of the block that the game didn't take. If it has a file there, that one isn't of the
    /// block.
    pub without: BTreeSet<String>,
}

/// The files to keep of a block, by their path in the game.
pub(crate) fn keep(
    block: &Block,
    origin: &Origin,
    without: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    let folder = format!("{KEPT}/{}", block.manifest.name);
    let written = Written {
        origin: origin.clone(),
        without: without.clone(),
        sha256: digest(&block.files),
    };
    let written = serde_json::to_string_pretty(&written).unwrap_or_default() + "\n";
    let files = block.files.iter();
    files
        .map(|(name, text)| (format!("{folder}/{name}"), text.clone()))
        .chain([(format!("{folder}/{ORIGIN}"), written)])
        .collect()
}

impl Game {
    /// The names of the blocks that it has.
    #[must_use]
    pub fn blocks(&self) -> Vec<&str> {
        let names = self.files.keys().filter_map(|file| {
            let (name, file) = file
                .strip_prefix(KEPT)?
                .strip_prefix('/')?
                .split_once('/')?;
            (file == ORIGIN).then_some(name)
        });
        names.collect()
    }

    /// The copy of a block that it has.
    ///
    /// # Errors
    /// If there is none, or somebody changed the copy.
    pub fn kept(&self, name: &str) -> Result<Kept, Refused> {
        let folder = format!("{KEPT}/{name}/");
        let mut files: BTreeMap<String, String> = self
            .files
            .iter()
            .filter_map(|(file, text)| Some((file.strip_prefix(&folder)?.into(), text.clone())))
            .collect();
        let origin = files.remove(ORIGIN);
        let origin = origin.ok_or_else(|| Refused::one(format!("the game has no `{name}`")))?;
        let written: Written = serde_json::from_str(&origin)
            .map_err(|e| Refused::one(format!("{folder}{ORIGIN}: {e}")))?;
        if digest(&files) != written.sha256 {
            return Err(Refused::one(format!(
                "somebody changed a file in {folder}. That is the block as it came, so take the \
                 change back, and change the files of the game instead"
            )));
        }
        let block = Block::from_files(files)?;
        Ok(Kept {
            block,
            origin: written.origin,
            without: written.without,
        })
    }
}

fn digest(files: &BTreeMap<String, String>) -> String {
    let mut hash = Sha256::new();
    for text in files.iter().flat_map(|(name, text)| [name, text]) {
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text);
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}
