//! Where a block of a game came from.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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
    /// Of all files of the copy, also of its bytes. An update takes what differs from the copy for a
    /// change of the game, so a copy that somebody edited would give a wrong merge without a word.
    sha256: String,
    /// The files of the copy that a hub can't keep as they are, by their name in the block. A hub
    /// writes only data and text files, and data in its own way.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    files: BTreeMap<String, String>,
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

/// The files to keep of a block, by their path in the game: the texts, and the files of bytes. For a
/// game in a hub, all but its texts go into `origin.json`. A hub takes no block with bytes.
pub(crate) fn keep(
    block: &Block,
    origin: &Origin,
    without: &BTreeSet<String>,
    game: &Game,
) -> (BTreeMap<String, String>, BTreeMap<String, Vec<u8>>) {
    let folder = format!("{}/{}", game.origins(), block.manifest.name);
    let packs = game.form.is_some();
    let (packed, files): (BTreeMap<_, _>, BTreeMap<_, _>) = block
        .files
        .iter()
        .map(|(name, text)| (name.clone(), text.clone()))
        .partition(|(name, _)| packs && !is_text(name));
    let written = Written {
        origin: origin.clone(),
        without: without.clone(),
        sha256: digest(&block.files, &block.bytes),
        files: packed,
    };
    let written = serde_json::to_string_pretty(&written).unwrap_or_default() + "\n";
    let texts = files
        .into_iter()
        .map(|(name, text)| (format!("{folder}/{name}"), text))
        .chain([(format!("{folder}/{ORIGIN}"), written)])
        .collect();
    let bytes = block.bytes.iter();
    let bytes = bytes.map(|(name, bytes)| (format!("{folder}/{name}"), bytes.clone()));
    (texts, bytes.collect())
}

/// Whether a hub keeps this file as it is.
fn is_text(name: &str) -> bool {
    let end = name
        .rsplit_once('.')
        .map(|(_, end)| end.to_ascii_lowercase());
    matches!(end.as_deref(), Some("md" | "txt"))
}

impl Game {
    /// The names of the blocks that it has.
    #[must_use]
    pub fn blocks(&self) -> Vec<&str> {
        let names = self.files.keys().filter_map(|file| {
            let (name, file) = file
                .strip_prefix(self.origins())?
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
        let folder = format!("{}/{name}/", self.origins());
        let mut files: BTreeMap<String, String> = self
            .files
            .iter()
            .filter_map(|(file, text)| Some((file.strip_prefix(&folder)?.into(), text.clone())))
            .collect();
        let origin = files.remove(ORIGIN);
        let origin = origin.ok_or_else(|| match self.is_project() {
            true => Refused::one(format!(
                "the project has no {folder}{ORIGIN}, the block `{name}` as it came. Only a block \
                 that `kepler block add` brought can be updated"
            )),
            false => Refused::one(format!("the game has no `{name}`")),
        })?;
        let written: Written = serde_json::from_str(&origin)
            .map_err(|e| Refused::one(format!("{folder}{ORIGIN}: {e}")))?;
        for (name, text) in written.files {
            if files.insert(name.clone(), text).is_some() {
                let why = format!("{folder}{ORIGIN} has {name:?}, and so has the folder");
                return Err(Refused::one(why));
            }
        }
        let bytes: BTreeMap<String, Vec<u8>> = self
            .bytes
            .iter()
            .filter_map(|(file, bytes)| Some((file.strip_prefix(&folder)?.into(), bytes.clone())))
            .collect();
        if digest(&files, &bytes) != written.sha256 {
            let own = match self.is_project() {
                true => format!("{}/{name}/", crate::project::BLOCKS),
                false => "the files of the game".into(),
            };
            return Err(Refused::one(format!(
                "somebody changed a file in {folder}. That is the block as it came, so take the \
                 change back, and change {own} instead"
            )));
        }
        let block = self.formed(&Block::from_parts(files, bytes)?)?;
        Ok(Kept {
            block,
            origin: written.origin,
            without: written.without,
        })
    }
}

/// A copy without bytes has the hash that it had before blocks could have bytes.
fn digest(files: &BTreeMap<String, String>, bytes: &BTreeMap<String, Vec<u8>>) -> String {
    let mut hash = Sha256::new();
    for text in files.iter().flat_map(|(name, text)| [name, text]) {
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text);
    }
    if !bytes.is_empty() {
        // No text is that long, so this can't be the length of one.
        hash.update(u64::MAX.to_le_bytes());
    }
    let bytes = bytes.iter();
    for part in bytes.flat_map(|(name, bytes)| [name.as_bytes(), bytes.as_slice()]) {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}
