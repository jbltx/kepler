//! Checks the names that documents use of each other.

use crate::names::{Target, each_definition, each_reference};
use crate::report::Problems;
use crate::value::clip;
use crate::{Document, Refused};
use std::collections::BTreeMap;
use std::ops::Bound;
use std::rc::Rc;

/// All names of a game.
struct Names {
    /// With the document that defines each. A refused one has no place.
    all: BTreeMap<Target, BTreeMap<String, Option<usize>>>,
    /// The set of each attribute.
    sets: BTreeMap<String, Rc<str>>,
    /// Whether some document couldn't be read far enough to tell what it defines.
    unsure: bool,
}

/// Checks that each name that a document uses is that of one thing, of the right kind.
///
/// What a refused document defines counts as there: its own problems are enough.
pub(crate) fn check(documents: &mut [Document], refused: &[Refused], problems: &mut Problems) {
    let names = define(documents, refused, problems);
    let no_tags = !names.unsure && !names.all.contains_key(&Target::Tag);
    let mut told = false;
    for document in documents {
        let room = problems.room();
        let mut wrong = Vec::new();
        let moves = &document.moves;
        each_reference(
            document.kind,
            &mut document.value,
            &mut |target, name, path| {
                // One more than fits is enough to know that there are more.
                if wrong.len() > room {
                    return;
                }
                let missing = if target == Target::Tag && no_tags {
                    // One problem, because one new document solves it for all tags.
                    let first = !std::mem::replace(&mut told, true);
                    first.then(|| "no document registers tags: add a `TagRegistry`".into())
                } else {
                    let full = moves.name_with_set(path);
                    // Nobody reads the message of the one that doesn't fit, and a hint is slow.
                    names.missing(target, name, full, wrong.len() < room)
                };
                if let Some(message) = missing {
                    wrong.push((path.to_owned(), message));
                }
            },
        );
        for (path, message) in wrong {
            document.tell(problems, &path, "reference", message);
        }
    }
}

fn define(documents: &mut [Document], refused: &[Refused], problems: &mut Problems) -> Names {
    let mut names = Names {
        all: BTreeMap::new(),
        sets: BTreeMap::new(),
        unsure: refused.iter().any(Option::is_none),
    };
    // The second of two equal names is the wrong one, in the order in which an author sees the files.
    let mut order: Vec<usize> = (0..documents.len()).collect();
    order.sort_by_key(|i| (&documents[*i].source, documents[*i].index));
    for i in order {
        let room = problems.room();
        let mut twice = Vec::new();
        let document = &mut documents[i];
        // Each attribute of the set refers to it, and the name can be long.
        let set: Rc<str> = document.name().unwrap_or_default().into();
        each_definition(
            document.kind,
            &mut document.value,
            &mut |target, name, path| {
                let of_kind = names.all.entry(target).or_default();
                if let Some(Some(first)) = of_kind.get(name.as_str()) {
                    if twice.len() <= room {
                        twice.push((path.to_owned(), target, name.clone(), *first));
                    }
                    return;
                }
                of_kind.insert(name.clone(), Some(i));
                if target == Target::Attribute {
                    names.sets.insert(name.clone(), set.clone());
                }
            },
        );
        for (path, target, name, first) in twice {
            let message = format!(
                "`{}` is already {} in {}: rename one of them",
                clip(&name),
                target.with_article(),
                documents[first].source
            );
            documents[i].tell(problems, &path, "duplicate", message);
        }
    }
    for (target, name) in refused.iter().flatten().flatten() {
        let of_kind = names.all.entry(*target).or_default();
        of_kind.entry(name.clone()).or_insert(None);
    }
    names
}

impl Names {
    fn has(&self, target: Target, name: &str) -> bool {
        let Some(names) = self.all.get(&target) else {
            return false;
        };
        names.contains_key(name)
            || target == Target::Tag && {
                // `State.Debuff` is there if `State.Debuff.Stunned` is (§7).
                let below = format!("{name}.");
                let from = (Bound::Included(below.as_str()), Bound::Unbounded);
                let next = names.range::<str, _>(from).next();
                next.is_some_and(|(tag, _)| tag.starts_with(&below))
            }
    }

    /// What is wrong with a name, if it is. `full` is an attribute's name with its set. `hint` asks
    /// for a similar name too.
    fn missing(
        &self,
        target: Target,
        name: &str,
        full: Option<&str>,
        hint: bool,
    ) -> Option<String> {
        if self.has(target, name) {
            // Without a set, the attribute is in a refused document.
            let (set, _) = full?.split_once('.')?;
            let right = self.sets.get(name).filter(|right| &***right != set)?;
            return Some(format!(
                "the set `{}` has no attribute `{}`: it is in `{}`",
                clip(set),
                clip(name),
                clip(right)
            ));
        }
        if self.unsure {
            return None;
        }
        let shown = clip(full.unwrap_or(name));
        let mut others = self.all.keys().filter(|other| **other != target);
        if let Some(other) = others.find(|other| self.has(**other, name)) {
            return Some(format!(
                "`{shown}` is {}, and this has to be {}",
                other.with_article(),
                target.with_article()
            ));
        }
        let known = self.all.get(&target).filter(|_| hint);
        let hint = known.and_then(|known| closest(name, known.keys()));
        let hint = hint.map_or(String::new(), |hint| format!(": did you mean `{hint}`?"));
        let what = target.with_article();
        Some(format!("`{shown}` isn't {what} in any document{hint}"))
    }
}

/// The name that somebody most likely meant.
fn closest<'a>(name: &str, known: impl ExactSizeIterator<Item = &'a String>) -> Option<&'a str> {
    // A document can be hostile. This takes too long for long names, or too many.
    const LONGEST: usize = 100;
    const MOST: usize = 10_000;
    if name.len() > LONGEST || known.len() > MOST {
        return None;
    }
    let limit = (name.chars().count() / 4).clamp(1, 3);
    let near = known
        .filter(|other| other.len() <= LONGEST)
        .map(|other| (distance(name, other), other));
    let (_, best) = near
        .filter(|(distance, _)| *distance <= limit)
        .min_by_key(|(distance, _)| *distance)?;
    Some(best)
}

/// How many letters to add, remove or change. Capitals don't count.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.to_lowercase().chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.to_lowercase().chars().enumerate() {
        let mut before = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let change = before + usize::from(x != *y);
            before = row[j + 1];
            row[j + 1] = change.min(before + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}
