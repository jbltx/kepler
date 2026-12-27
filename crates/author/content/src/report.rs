//! What is wrong with a document, for people and for agents.

use serde::Serialize;
use std::collections::BTreeSet;
use std::fmt;

/// The most problems that one report lists. A broken document has far fewer; a hostile one can have
/// millions.
pub const MAX_PROBLEMS: usize = 100;

/// Something to tell the author about one place in a document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    /// The name that the caller gave to the text.
    pub source: String,
    /// Which document of the text, from 0. A YAML file can hold several.
    pub document: usize,
    /// A JSON pointer to the value, as the author wrote it. Empty for the whole document.
    pub path: String,
    /// What was broken: a keyword of JSON Schema such as `required`, or one of
    /// - `syntax`: the text isn't YAML or JSON
    /// - `limit`: it's too large or too deep
    /// - `portable`: YAML 1.1 and 1.2 read it differently, or JSON can't hold it
    /// - `duplicate`: the same key or name twice
    /// - `order`: points of a curve aren't in ascending order
    /// - `reference`: a name that can't be one, or that nothing of the right kind has
    /// - `unsupported`: valid, but this version of Kepler can't do it, or does nothing with it
    /// - `spelling`, only for a note: the format writes it another way
    /// - `mismatch`, only for a note: `kind` and `$schema` disagree
    pub rule: &'static str,
    /// What is wrong and what is allowed.
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.source)?;
        if self.document > 0 {
            write!(f, " (document {})", self.document + 1)?;
        }
        if !self.path.is_empty() {
            write!(f, "#{}", self.path)?;
        }
        write!(f, ": {}", self.message)
    }
}

/// Collects problems, up to a limit.
#[derive(Debug, Default)]
pub(crate) struct Problems {
    pub source: String,
    pub document: usize,
    pub list: Vec<Problem>,
    /// Whether there were more than fit.
    pub more: bool,
    /// The documents with a problem, also with one that didn't fit.
    pub refused: BTreeSet<usize>,
}

impl Problems {
    pub fn new(source: &str) -> Self {
        Self {
            source: source.into(),
            ..Self::default()
        }
    }

    /// How many more problems fit.
    pub fn room(&self) -> usize {
        MAX_PROBLEMS - self.list.len()
    }

    pub fn add(&mut self, path: &str, rule: &'static str, message: impl Into<String>) {
        let problem = Problem {
            source: self.source.clone(),
            document: self.document,
            path: path.into(),
            rule,
            message: message.into(),
        };
        self.refused.insert(self.document);
        // Two parts of a schema can ask for the same.
        if self.list.contains(&problem) {
            return;
        }
        if self.list.len() == MAX_PROBLEMS {
            self.more = true;
        } else {
            self.list.push(problem);
        }
    }
}

/// Runs `inside` with one more step at the end of a JSON pointer.
pub(crate) fn at<T>(path: &mut String, step: &str, inside: impl FnOnce(&mut String) -> T) -> T {
    let before = path.len();
    push_step(path, step);
    let result = inside(path);
    path.truncate(before);
    result
}

pub(crate) fn push_step(path: &mut String, step: &str) {
    path.push('/');
    for c in step.chars() {
        match c {
            '~' => path.push_str("~0"),
            '/' => path.push_str("~1"),
            c => path.push(c),
        }
    }
}
