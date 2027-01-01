//! Reads the UGAS documents of a game: from the text that an author wrote to the long form that the
//! rest of the engine uses, or to a list of everything that is wrong with it.
//!
//! [`check`] is a function from a text to a [`Report`]. It uses no files, never panics on a broken
//! text, and takes a bounded amount of memory. [`check_folder`] calls it for a whole folder.
//!
//! [`load`] takes the reports of all documents of a game. It checks the names that they use of each
//! other, and turns them into what the engine runs. [`load_folder`] does all of it for a folder.

mod convert;
#[cfg(test)]
mod corpus;
mod fields;
mod files;
mod folder;
mod game;
mod kind;
mod links;
mod long;
mod names;
mod read;
mod report;
mod rules;
mod scalar;
mod scene;
mod schema;
mod spelling;
mod value;
mod yaml;

pub use files::{Disk, Entry, Files, Memory};
pub use folder::{check_folder, check_folder_in, load_folder};
pub use game::{Game, Load, load};
pub use kind::Kind;
pub use read::{Format, MAX_DEPTH, MAX_KEY, MAX_TEXT};
pub use report::{MAX_PROBLEMS, Problem};
pub use scene::{Placement, Region, Scene, Shape, SpawnPoint};
pub use value::{Map, Value};

use names::Target;
use report::Problems;
use schema::Checker;
use spelling::Moves;

/// A valid document.
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub kind: Kind,
    /// Its long form (§1.3), without any short form or guessed spelling.
    pub value: Value,
    /// The name that the caller gave to its text.
    pub source: String,
    /// Which document of the text it is, from 0.
    pub index: usize,
    moves: Moves,
}

impl Document {
    /// The name that it gives itself. An input mapping and a save have none.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.value.as_map()?.get("name")?.as_text()
    }

    /// Adds a problem of this document. `path` is one in its long form.
    fn tell(&self, problems: &mut Problems, path: &str, rule: &'static str, message: String) {
        problems.source.clone_from(&self.source);
        problems.document = self.index;
        problems.add(&self.moves.written(path), rule, message);
    }
}

/// What a refused document would define. `None` if nobody can tell.
type Refused = Option<Vec<(Target, String)>>;

fn defined(kind: Kind, value: &mut Value) -> Vec<(Target, String)> {
    let mut names = Vec::new();
    names::each_definition(kind, value, &mut |target, name, _| {
        names.push((target, name.clone()));
    });
    names
}

/// What a text holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// The valid documents. The others have a problem.
    pub documents: Vec<Document>,
    /// Why the text has to be refused. Empty if everything is valid.
    pub problems: Vec<Problem>,
    /// What an author should know but doesn't have to change.
    pub notes: Vec<Problem>,
    /// Whether there are more problems or notes than [`MAX_PROBLEMS`].
    pub more: bool,
    refused: Vec<Refused>,
}

impl Report {
    fn new(
        documents: Vec<Document>,
        refused: Vec<Refused>,
        problems: Problems,
        notes: Problems,
    ) -> Self {
        Self {
            documents,
            refused,
            more: problems.more || notes.more,
            problems: problems.list,
            notes: notes.list,
        }
    }

    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.problems.is_empty()
    }
}

/// Reads a text and checks each document in it. `source` is the name of the text in the messages.
///
/// A document names its type with `kind` or `$schema`.
#[must_use]
pub fn check(source: &str, text: &str, format: Format) -> Report {
    check_kind(source, text, format, None)
}

/// Like [`check`], for a text whose documents belong to a place that takes only one kind. They
/// don't have to name it then, and can't name another one.
#[must_use]
pub fn check_as(kind: Kind, source: &str, text: &str, format: Format) -> Report {
    check_kind(source, text, format, Some(kind))
}

fn check_kind(source: &str, text: &str, format: Format, expected: Option<Kind>) -> Report {
    let mut problems = Problems::new(source);
    let mut notes = Problems::new(source);
    let trees = read::read(text, format, &mut problems);
    if trees.is_empty() && problems.list.is_empty() {
        problems.add("", "required", "holds no document");
    }
    let mut documents = Vec::new();
    let mut refused = Vec::new();
    if trees.is_empty() {
        refused.push(None);
    }
    for (index, tree) in trees {
        problems.document = index;
        notes.document = index;
        let Some(kind) = kind::find(&tree, expected, &mut problems, &mut notes) else {
            refused.push(None);
            continue;
        };
        // A scalar that couldn't be read is only a guess, so a document with one isn't valid, even
        // if it fits its schema.
        match normalize(kind, tree, &mut problems, &mut notes) {
            Ok((value, moves)) if !problems.refused.contains(&index) => documents.push(Document {
                kind,
                value,
                source: source.into(),
                index,
                moves,
            }),
            Ok((mut value, _)) | Err(mut value) => refused.push(Some(defined(kind, &mut value))),
        }
    }
    Report::new(documents, refused, problems, notes)
}

/// The long form of a document, or the document itself if it has problems.
fn normalize(
    kind: Kind,
    mut tree: Value,
    problems: &mut Problems,
    notes: &mut Problems,
) -> Result<(Value, Moves), Value> {
    let mut moves = spelling::rewrite(kind, &mut tree, notes);
    let mut found = Problems::default();
    let root = schema::of(kind);
    Checker {
        root,
        problems: &mut found,
        path: String::new(),
    }
    .check(root, &tree);
    if found.list.is_empty() {
        rules::check(kind, &mut tree, &mut found);
    }
    if found.list.is_empty() {
        let value = long::long_form(kind, tree, &mut moves);
        return Ok((value, moves));
    }
    for problem in found.list {
        problems.add(&moves.written(&problem.path), problem.rule, problem.message);
    }
    problems.more |= found.more;
    Err(tree)
}
