//! Finds overlaps in many paths without comparing each pair.

use std::{collections::BTreeMap, collections::BTreeSet, ops::Bound};

use kepler_protocol::{Path, Pattern};

#[derive(Default)]
struct Document {
    path: Option<Path>,
    pointers: BTreeSet<String>,
}

/// A set of paths.
#[derive(Default)]
pub(crate) struct Paths(BTreeMap<String, Document>);

impl Extend<Path> for Paths {
    fn extend<T: IntoIterator<Item = Path>>(&mut self, paths: T) {
        for path in paths {
            let document = self.0.entry(path.doc().to_ascii_lowercase()).or_default();
            document.pointers.insert(path.pointer().into());
            document.path.get_or_insert(path);
        }
    }
}

/// What `text` starts with, up to each of its `/`.
fn above(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices('/').map(|(end, _)| &text[..end])
}

/// The first of some sorted names after `name` + `/` is below it if any is.
fn is_below<'a>(name: &str, mut next: impl FnMut(&str) -> Option<&'a String>) -> bool {
    let folder = format!("{name}/");
    next(&folder).is_some_and(|next| next.starts_with(&folder))
}

impl Paths {
    /// Whether [`Path::overlaps`] holds for one of them.
    pub fn overlaps(&self, path: &Path) -> bool {
        let doc = path.doc().to_ascii_lowercase();
        let from = |start: &str| (Bound::Included(start.to_owned()), Bound::Unbounded);
        if above(&doc).any(|folder| self.0.contains_key(folder))
            || is_below(&doc, |start| {
                self.0.range(from(start)).next().map(|(d, _)| d)
            })
        {
            return true;
        }
        let pointer = path.pointer();
        self.0.get(&doc).is_some_and(|Document { pointers, .. }| {
            pointers.contains(pointer)
                || above(pointer).any(|holder| pointers.contains(holder))
                || is_below(pointer, |start| pointers.range(from(start)).next())
        })
    }

    /// Whether one of them is in a document of `pattern`.
    pub fn matches(&self, pattern: &Pattern) -> bool {
        let mut paths = self
            .0
            .values()
            .filter_map(|document| document.path.as_ref());
        paths.any(|path| pattern.matches(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_finds_the_same_overlaps_as_each_pair() {
        let all = [
            "a", "A", "a/b", "a/B/c", "a-b", "a.b", "ab", "b", "a#/", "a#//", "a#/x", "a#/X",
            "a#/x/", "a#/x/y", "a#/x-y", "a#/xy", "a#/x/y/z", "a/b#/x", "a/b#/x/y", "b#/x",
        ];
        let all = all.map(|path| Path::parse(path).unwrap());
        for a in &all {
            for b in &all {
                let mut set = Paths::default();
                set.extend([a.clone()]);
                assert_eq!(set.overlaps(b), a.overlaps(b), "{a} and {b}");
                // Others around it hide nothing.
                let others = all.iter().filter(|other| !other.overlaps(b));
                set.extend(others.cloned());
                assert_eq!(set.overlaps(b), a.overlaps(b), "{a} and {b}, with others");
            }
        }
    }
}
