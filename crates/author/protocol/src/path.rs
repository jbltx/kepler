//! How to name a document, or a value inside one.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A document in the project, and optionally a value inside it.
///
/// `effects/burn.json#/period` is the document `effects/burn.json` and the JSON pointer `/period`.
///
/// The document is always inside the project: a path that is absolute, or that holds `..`, `\` or
/// `:`, doesn't parse. So the hub can join it to the project folder. It must still refuse symbolic
/// links that lead outside.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Path {
    doc: String,
    /// Empty, or starts with `/`.
    pointer: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadPath {
    pub path: String,
    pub reason: &'static str,
}

impl fmt::Display for BadPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bad path {:?}: {}", self.path, self.reason)
    }
}

impl std::error::Error for BadPath {}

fn check_doc(doc: &str) -> Result<(), &'static str> {
    if doc.is_empty() {
        return Err("it names no document");
    }
    if doc.contains(['\\', ':', '#']) || doc.contains(char::is_control) {
        return Err("a document can't contain `\\`, `:`, `#` or control characters");
    }
    // Windows drops a dot or space at the end, so `a.` and `a` would be one file.
    let bad = |s: &str| s.is_empty() || s.ends_with(['.', ' ']) || s.starts_with(' ');
    if doc.split('/').any(bad) {
        return Err("each part between `/` needs a name that doesn't end in a dot or space");
    }
    Ok(())
}

fn check_pointer(pointer: &str) -> Result<(), &'static str> {
    if !pointer.starts_with('/') {
        return Err("the part after `#` must start with `/`");
    }
    let mut rest = pointer.split('~').skip(1);
    if rest.any(|s| !s.starts_with(['0', '1'])) {
        return Err("in a JSON pointer, `~` is written `~0` and `/` is written `~1`");
    }
    Ok(())
}

impl Path {
    /// # Errors
    /// If the document could lie outside the project, or the pointer isn't a JSON pointer.
    pub fn parse(text: &str) -> Result<Self, BadPath> {
        let (doc, pointer) = match text.split_once('#') {
            Some((doc, pointer)) => (doc, Some(pointer)),
            None => (text, None),
        };
        check_doc(doc)
            .and_then(|()| pointer.map_or(Ok(()), check_pointer))
            .map_err(|reason| BadPath {
                path: text.into(),
                reason,
            })?;
        Ok(Self {
            doc: doc.into(),
            pointer: pointer.unwrap_or_default().into(),
        })
    }

    /// The document, relative to the project, with `/` between folders.
    #[must_use]
    pub fn doc(&self) -> &str {
        &self.doc
    }

    /// The JSON pointer in the document. Empty for the whole document.
    #[must_use]
    pub fn pointer(&self) -> &str {
        &self.pointer
    }

    /// The value that holds this one. `None` for a whole document.
    #[must_use]
    pub fn parent(&self) -> Option<Self> {
        let (parent, _) = self.pointer.rsplit_once('/')?;
        Some(Self {
            doc: self.doc.clone(),
            pointer: parent.into(),
        })
    }

    /// Whether a change to one can change the other: they are equal, or one holds the other.
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        let holds = |a: &str, b: &str| {
            b.strip_prefix(a)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        self.doc == other.doc
            && (holds(&self.pointer, &other.pointer) || holds(&other.pointer, &self.pointer))
    }
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.doc)?;
        if !self.pointer.is_empty() {
            write!(f, "#{}", self.pointer)?;
        }
        Ok(())
    }
}

impl TryFrom<String> for Path {
    type Error = BadPath;
    fn try_from(text: String) -> Result<Self, BadPath> {
        Self::parse(&text)
    }
}

impl From<Path> for String {
    fn from(path: Path) -> Self {
        path.to_string()
    }
}

/// A set of documents: `abilities/fire/**` or `scenes/*/lights.json`.
///
/// `*` stands for one folder or file name, `**` at the end for everything below.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Pattern(String);

impl Pattern {
    /// # Errors
    /// If it could match outside the project, or uses `*` in another way.
    pub fn parse(text: &str) -> Result<Self, BadPath> {
        let parts: Vec<&str> = text.split('/').collect();
        let star = |(i, part): (usize, &&str)| match *part {
            "*" => true,
            "**" => i + 1 == parts.len(),
            _ => !part.contains('*'),
        };
        let reason = if parts.iter().enumerate().all(star) {
            check_doc(text).err()
        } else {
            Some("`*` stands for a whole name, and `**` only comes last")
        };
        match reason {
            None => Ok(Self(text.into())),
            Some(reason) => Err(BadPath {
                path: text.into(),
                reason,
            }),
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn matches(&self, path: &Path) -> bool {
        // A document has no `*`-only name that isn't literal, so a path is a pattern of itself.
        overlap(&self.0, path.doc(), false)
    }

    /// Whether some document could match both.
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        overlap(&self.0, &other.0, true)
    }
}

fn overlap(a: &str, b: &str, b_is_pattern: bool) -> bool {
    let (mut a, mut b) = (a.split('/'), b.split('/'));
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            // `**` needs at least one name below the folder.
            (Some("**"), Some(_)) => return true,
            (Some(_), Some("**")) if b_is_pattern => return true,
            (Some(x), Some(y)) if x == y || x == "*" || (b_is_pattern && y == "*") => {}
            _ => return false,
        }
    }
}

impl TryFrom<String> for Pattern {
    type Error = BadPath;
    fn try_from(text: String) -> Result<Self, BadPath> {
        Self::parse(&text)
    }
}

impl From<Pattern> for String {
    fn from(pattern: Pattern) -> Self {
        pattern.0
    }
}
