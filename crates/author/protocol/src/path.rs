//! How to name a document, or a value inside one.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A document in the project, and optionally a value inside it.
///
/// `effects/burn.json#/period` is the document `effects/burn.json` and the JSON pointer `/period`.
///
/// Each file or folder name has only ASCII letters, digits, `_`, `-` and `.`. It doesn't end in a
/// dot, and isn't `.git` or a Windows device such as `CON.json`. The whole name of a document, with its
/// folders, has at most [`MAX_DOC`] characters. So a document is a valid file on every platform and
/// always inside the project, and the hub can join it to the project folder. It must still refuse
/// symbolic links that lead outside, and a document whose folder is already a document.
///
/// A path that parses isn't always safe to write. Build scripts, CI workflows and agent settings
/// can run code or change the gates, and no list of names covers them all. The hub has to check
/// that a session may write them.
///
/// Two spellings that differ only in case are one document, as on macOS and Windows. `==` compares
/// the spelling, so use [`Path::overlaps`] to find conflicts.
///
/// **Names in arrays.** In an array, a key that isn't an index names the element whose `name` is
/// that key: `playtests/lava.json#/steps/burnt/attributes`. Exactly one element must have it. The
/// hub turns the key into that element's index, as the request's revision has it, before anything
/// else. So conflicts and the log only ever see indices.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Path {
    doc: String,
    /// Empty, or starts with `/`.
    pointer: String,
}

/// The most characters in the name of a document, with its folders. The pointer doesn't count.
///
/// Windows allows 259 for the full path of a file and 247 for a folder. This leaves 120 for the
/// project folder. It also keeps each name below the 255 bytes that file systems allow.
pub const MAX_DOC: usize = 128;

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

/// Checks one file or folder name.
fn check_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        return Err("a file or folder name is missing");
    }
    // Outside ASCII, file systems disagree on which spellings are one file: `é` has two on macOS.
    // `~` is out because Windows has short names: `GE_BUR~1.JSO` can be `GE_Burning.json`.
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    if !name.chars().all(allowed) {
        return Err("a file or folder name has only ASCII letters, digits, `_`, `-` and `.`");
    }
    // This also refuses `.` and `..`. Windows drops the dot, so `a.` and `a` would be one file.
    if name.ends_with('.') {
        return Err("a file or folder name can't end in a dot");
    }
    // Git runs hooks and commands from here. The rules above refuse its other spellings on Windows:
    // `.git.`, `.git ` and `GIT~1`.
    if same(name, ".git") {
        return Err("`.git` belongs to git, not to the project");
    }
    // Windows opens the device whatever the extension.
    let stem = name.split('.').next().unwrap_or_default();
    let stem = stem.to_ascii_lowercase();
    let port = |s: &str| s.len() == 1 && s.as_bytes()[0].is_ascii_digit();
    let numbered = stem
        .strip_prefix("com")
        .or_else(|| stem.strip_prefix("lpt"));
    if matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || numbered.is_some_and(port) {
        return Err("Windows reserves this name for a device");
    }
    Ok(())
}

fn check_length(doc: &str) -> Result<(), &'static str> {
    if doc.len() > MAX_DOC {
        return Err("a document name, with its folders, has at most 128 characters");
    }
    Ok(())
}

fn check_doc(doc: &str) -> Result<(), &'static str> {
    check_length(doc)?;
    doc.split('/').try_for_each(check_name)
}

/// Whether two names are one file where case doesn't count. Names are ASCII, so this is exact.
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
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
    /// If the document name is too long, a file or folder name isn't allowed, or the pointer isn't a
    /// JSON pointer.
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

    /// The document, relative to the project, with `/` between folders, as its author spelled it.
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
    ///
    /// `a` and `a/b.json` overlap too, because `a` can't be both a file and a folder.
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        let holds = |a: &str, b: &str| {
            b.strip_prefix(a)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        let folder_of = |a: &str, b: &str| {
            let (start, rest) = b.split_at_checked(a.len()).unwrap_or_default();
            same(a, start) && rest.starts_with('/')
        };
        if folder_of(&self.doc, &other.doc) || folder_of(&other.doc, &self.doc) {
            return true;
        }
        same(&self.doc, &other.doc)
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

macro_rules! narrow_paths {
    ($($(#[$doc:meta])* $name:ident($check:expr, $reason:literal);)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(try_from = "Path")]
        pub struct $name(Path);

        impl $name {
            #[must_use]
            pub fn path(&self) -> &Path {
                &self.0
            }
        }

        impl TryFrom<Path> for $name {
            type Error = BadPath;
            fn try_from(path: Path) -> Result<Self, BadPath> {
                if $check(&path) {
                    return Ok(Self(path));
                }
                Err(BadPath { path: path.to_string(), reason: $reason })
            }
        }
    )*};
}

narrow_paths! {
    /// The path of a whole document, without a pointer.
    Document(|path: &Path| path.pointer().is_empty(), "expected a whole document, without `#`");
    /// A place in an array: the pointer ends in an index, or in `-` for the end.
    ///
    /// The hub must check that there is an array, and that the index isn't past its end.
    Place(is_place, "expected a pointer that ends in an array index or `-`");
}

fn is_place(path: &Path) -> bool {
    let Some((_, key)) = path.pointer().rsplit_once('/') else {
        return false;
    };
    // JSON pointers have no leading zeros.
    let index = key == "0" || !key.starts_with('0') && key.bytes().all(|b| b.is_ascii_digit());
    key == "-" || index && !key.is_empty()
}

/// A set of documents: `abilities/fire/**` or `scenes/*/lights.json`.
///
/// `*` stands for one folder or file name, `**` at the end for everything below. Other names follow
/// the rules of [`Path`], and case doesn't count. A pattern has at most [`MAX_DOC`] characters too.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Pattern(String);

impl Pattern {
    /// # Errors
    /// If the pattern is too long, a name isn't allowed in a [`Path`], or `*` is used in another way.
    pub fn parse(text: &str) -> Result<Self, BadPath> {
        let last = text.split('/').count() - 1;
        let check = |(i, name): (usize, &str)| match name {
            "*" => Ok(()),
            "**" if i == last => Ok(()),
            _ if name.contains('*') => Err("`*` stands for a whole name, and `**` only comes last"),
            _ => check_name(name),
        };
        let names = || text.split('/').enumerate().try_for_each(check);
        match check_length(text).and_then(|()| names()) {
            Ok(()) => Ok(Self(text.into())),
            Err(reason) => Err(BadPath {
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
        // A document can't contain `*`, so it is a pattern that only matches itself.
        overlap(&self.0, path.doc())
    }

    /// Whether some document could match both.
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        overlap(&self.0, &other.0)
    }
}

fn overlap(a: &str, b: &str) -> bool {
    let (mut a, mut b) = (a.split('/'), b.split('/'));
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            // `**` needs at least one name below the folder.
            (Some("**"), Some(_)) | (Some(_), Some("**")) => return true,
            (Some(x), Some(y)) if same(x, y) || x == "*" || y == "*" => {}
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
