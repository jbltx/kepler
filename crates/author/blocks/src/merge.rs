//! Merges two changes of one text, line by line.

use std::ops::Range;

use similar::{Algorithm, DiffTag, capture_diff_slices};

/// Longer texts aren't merged. Two of them without a common line would take minutes.
const MAX_LINES: usize = 5_000;

/// A place that both changed in different ways.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Clash {
    /// Of the game's text, from 1.
    pub line: usize,
    pub mine: String,
    pub theirs: String,
}

/// The text with both changes. Changes that touch are one place, also if they share no line: nobody
/// can tell whether the two still make sense together.
///
/// # Errors
/// All places where they don't go together. There are none if a text is too long.
pub(crate) fn merge(base: &str, mine: &str, theirs: &str) -> Result<String, Vec<Clash>> {
    let [base, mine, theirs] =
        [base, mine, theirs].map(|text| text.split_inclusive('\n').collect::<Vec<_>>());
    if [&base, &mine, &theirs]
        .iter()
        .any(|lines| lines.len() > MAX_LINES)
    {
        return Err(vec![]);
    }
    let mut ours = Side::new(&base, &mine);
    let mut others = Side::new(&base, &theirs);
    let mut merged = String::new();
    let mut clashes = vec![];
    let mut done = 0;
    while let Some(start) = [ours.next(), others.next()].into_iter().flatten().min() {
        // Grows until neither side has a change that touches it.
        let mut end = start;
        while ours.take(&mut end) | others.take(&mut end) {}
        merged.extend(base[done..start].iter().copied());
        let (own, new) = (ours.group(start, end), others.group(start, end));
        let old = base[start..end].concat();
        let [own_text, new_text] = [mine[own.clone()].concat(), theirs[new].concat()];
        if own_text == old || own_text == new_text {
            merged += &new_text;
        } else if new_text == old {
            merged += &own_text;
        } else {
            clashes.push(Clash {
                line: own.start + 1,
                mine: own_text,
                theirs: new_text,
            });
        }
        done = end;
    }
    merged.extend(base[done..].iter().copied());
    if clashes.is_empty() {
        Ok(merged)
    } else {
        Err(clashes)
    }
}

/// What one side changed: lines of the base, and the lines in their place.
struct Side {
    changes: Vec<(Range<usize>, Range<usize>)>,
    /// How many of them are in a group already.
    taken: usize,
    /// Where the group starts in this side's text, less its start in the base.
    shift: isize,
    /// The same for what comes after the group.
    next_shift: isize,
}

impl Side {
    fn new(base: &[&str], changed: &[&str]) -> Self {
        let parts = capture_diff_slices(Algorithm::Myers, base, changed);
        let parts = parts.iter().map(|part| part.as_tag_tuple());
        Self {
            changes: parts
                .filter(|(tag, ..)| *tag != DiffTag::Equal)
                .map(|(_, old, new)| (old, new))
                .collect(),
            taken: 0,
            shift: 0,
            next_shift: 0,
        }
    }

    fn next(&self) -> Option<usize> {
        Some(self.changes.get(self.taken)?.0.start)
    }

    /// Takes the next change if it touches a group that ends here.
    fn take(&mut self, end: &mut usize) -> bool {
        let Some((old, new)) = self.changes.get(self.taken) else {
            return false;
        };
        if old.start > *end {
            return false;
        }
        *end = old.end.max(*end);
        self.taken += 1;
        self.next_shift = new.end.cast_signed() - old.end.cast_signed();
        true
    }

    /// The lines of this side for a group of lines of the base.
    fn group(&mut self, start: usize, end: usize) -> Range<usize> {
        let lines = start.strict_add_signed(self.shift)..end.strict_add_signed(self.next_shift);
        self.shift = self.next_shift;
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "a\nb\nc\nd\ne\nf\n";

    #[test]
    fn both_changes_are_there() {
        for (mine, theirs, both) in [
            (BASE, BASE, BASE),
            ("a\nB\nc\nd\ne\nf\n", BASE, "a\nB\nc\nd\ne\nf\n"),
            (BASE, "a\nb\nc\nd\n", "a\nb\nc\nd\n"),
            // Lines that came or went before the other change.
            (
                "0\n1\na\nb\nc\nd\ne\nf\n",
                "a\nb\nc\nd\nE\nf\n",
                "0\n1\na\nb\nc\nd\nE\nf\n",
            ),
            ("c\nd\ne\nf\n", "a\nb\nc\nd\ne\nf\ng\n", "c\nd\ne\nf\ng\n"),
            // The same change twice, and one more on each side.
            (
                "A\nb\nX\nd\ne\nf\n",
                "a\nb\nX\nd\ne\nF\n",
                "A\nb\nX\nd\ne\nF\n",
            ),
            ("", "", ""),
        ] {
            assert_eq!(
                merge(BASE, mine, theirs).unwrap(),
                both,
                "{mine:?} {theirs:?}"
            );
            assert_eq!(
                merge(BASE, theirs, mine).unwrap(),
                both,
                "{theirs:?} {mine:?}"
            );
        }
    }

    #[test]
    fn a_clash_says_where_and_what() {
        let clash = |line, mine: &str, theirs: &str| Clash {
            line,
            mine: mine.into(),
            theirs: theirs.into(),
        };
        let mine = "0\na\nB\nc\nd\ne\n";
        let theirs = "a\nX\nY\nc\nd\ne\nF\n";
        assert_eq!(
            merge(BASE, mine, theirs).unwrap_err(),
            [clash(3, "B\n", "X\nY\n"), clash(7, "", "F\n")]
        );
        // They only touch. Then a removal, and two texts in one place.
        assert_eq!(
            merge(BASE, "a\nB\nc\nd\ne\nf\n", "a\nb\nC\nd\ne\nf\n").unwrap_err(),
            [clash(2, "B\nc\n", "b\nC\n")]
        );
        assert_eq!(
            merge("", "a\n", "b\n").unwrap_err(),
            [clash(1, "a\n", "b\n")]
        );
        assert_eq!(
            merge("a", "a\nb", "a\n").unwrap_err(),
            [clash(1, "a\nb", "a\n")]
        );
    }

    #[test]
    fn a_very_long_text_is_not_merged() {
        let long = "a\n".repeat(MAX_LINES + 1);
        assert_eq!(merge(BASE, BASE, &long).unwrap_err(), []);
    }
}
