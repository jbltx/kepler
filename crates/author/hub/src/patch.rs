//! What changed between two versions of a text, so that the log doesn't hold a large document again
//! for each small edit.

use serde::{Deserialize, Serialize};

/// Texts are compared in pieces that end with one of these. A line is one, and so is a value in JSON
/// that has no lines.
const ENDS: [char; 2] = ['\n', ','];
/// Two texts are in step again where this many pieces are equal. One alone can be a bracket.
const IN_STEP: usize = 3;
/// How many pieces to look ahead for that.
const AHEAD: usize = 512;
/// What a splice costs in the log besides its text, about.
const COST: usize = 32;

/// Some text in place of another.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Splice {
    /// Where, in bytes of the old text. Each splice comes after the one before it.
    at: usize,
    /// How many bytes go away.
    #[serde(default, skip_serializing_if = "is_zero")]
    cut: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    put: String,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
fn is_zero(cut: &usize) -> bool {
    *cut == 0
}

/// About how many bytes this takes in the log.
pub(crate) fn size(patch: &[Splice]) -> usize {
    patch.iter().map(|splice| splice.put.len() + COST).sum()
}

/// The new text. `None` if the patch doesn't belong to the old one.
pub(crate) fn apply(old: &str, patch: &[Splice]) -> Option<String> {
    let put: usize = patch.iter().map(|splice| splice.put.len()).sum();
    let mut new = String::with_capacity(old.len() + put);
    let mut done = 0;
    for Splice { at, cut, put } in patch {
        new.push_str(old.get(done..*at)?);
        new.push_str(put);
        done = at.checked_add(*cut)?;
    }
    new.push_str(old.get(done..)?);
    // The hub keeps it.
    new.shrink_to_fit();
    Some(new)
}

/// How many bytes are equal from the start on. Whole blocks first, because that is much faster.
fn equal(old: &[u8], new: &[u8]) -> usize {
    const BLOCK: usize = 4096;
    let (old_blocks, _) = old.as_chunks::<BLOCK>();
    let (new_blocks, _) = new.as_chunks::<BLOCK>();
    let blocks = old_blocks.iter().zip(new_blocks);
    let same = blocks.take_while(|(old, new)| old == new).count() * BLOCK;
    let rest = old[same..].iter().zip(&new[same..]);
    same + rest.take_while(|(old, new)| old == new).count()
}

/// The same from the end on.
fn equal_end(old: &[u8], new: &[u8]) -> usize {
    const BLOCK: usize = 4096;
    let (_, old_blocks) = old.as_rchunks::<BLOCK>();
    let (_, new_blocks) = new.as_rchunks::<BLOCK>();
    let blocks = old_blocks.iter().rev().zip(new_blocks.iter().rev());
    let same = blocks.take_while(|(old, new)| old == new).count() * BLOCK;
    let (old, new) = (&old[..old.len() - same], &new[..new.len() - same]);
    let rest = old.iter().rev().zip(new.iter().rev());
    same + rest.take_while(|(old, new)| old == new).count()
}

/// Leads from the old text to the new one. It isn't always the shortest patch.
pub(crate) fn between(old: &str, new: &str) -> Vec<Splice> {
    let start = old.floor_char_boundary(equal(old.as_bytes(), new.as_bytes()));
    let (old, new) = (&old[start..], &new[start..]);
    let end = equal_end(old.as_bytes(), new.as_bytes());
    let end = old.len() - old.ceil_char_boundary(old.len() - end);
    let (old, new) = (&old[..old.len() - end], &new[..new.len() - end]);

    let mut patch = Vec::new();
    let mut add = |at, cut, put: &str| {
        if cut > 0 || !put.is_empty() {
            patch.push(Splice {
                at: start + at,
                cut,
                put: put.into(),
            });
        }
    };
    if old.len().min(new.len()) <= COST {
        add(0, old.len(), new);
        return patch;
    }
    let pieces = |text| str::split_inclusive(text, ENDS).collect::<Vec<_>>();
    let (olds, news) = (pieces(old), pieces(new));
    // The next piece of each, and the byte where it starts.
    let (mut a, mut b, mut old_at, mut new_at) = (0, 0, 0, 0);
    while a < olds.len() && b < news.len() {
        if olds[a] == news[b] {
            old_at += olds[a].len();
            new_at += news[b].len();
            (a, b) = (a + 1, b + 1);
            continue;
        }
        let Some((cut, put)) = in_step(&olds[a..], &news[b..]) else {
            break;
        };
        let bytes = |pieces: &[&str]| pieces.iter().map(|piece| piece.len()).sum::<usize>();
        let (cut_bytes, put_bytes) = (bytes(&olds[a..a + cut]), bytes(&news[b..b + put]));
        add(old_at, cut_bytes, &new[new_at..new_at + put_bytes]);
        (a, b) = (a + cut, b + put);
        old_at += cut_bytes;
        new_at += put_bytes;
    }
    add(old_at, old.len() - old_at, &new[new_at..]);
    patch
}

/// How many pieces of each to pass over until both are in step again. The nearest place counts.
fn in_step(old: &[&str], new: &[&str]) -> Option<(usize, usize)> {
    let is_in_step = |a: usize, b: usize| {
        let old = old.get(a..a + IN_STEP);
        old.is_some() && old == new.get(b..b + IN_STEP)
    };
    let mut places = (1..AHEAD).flat_map(|both| (0..=both).map(move |a| (a, both - a)));
    places.find(|(a, b)| is_in_step(*a, *b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(old: &str, new: &str) -> Vec<Splice> {
        let patch = between(old, new);
        assert_eq!(apply(old, &patch).as_deref(), Some(new), "{patch:?}");
        let line = serde_json::to_string(&patch).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Splice>>(&line).unwrap(), patch);
        patch
    }

    fn lines(count: usize) -> Vec<String> {
        (0..count)
            .map(|i| format!("  \"key{i}\": {i},\n"))
            .collect()
    }

    #[test]
    fn a_patch_leads_from_one_text_to_the_other() {
        let texts = [
            "",
            "a",
            "ab",
            "ba",
            "aaaa",
            "aaa",
            "é",
            "è",
            "aé",
            "aè",
            "éa",
            "日本",
            "日木",
            "\u{1f600}",
            "\u{1f601}",
            "a,b,c,d\n",
            "a,b,x,d\n",
            ",,,,",
            "\n\n",
        ];
        let long = |text: &str| format!("{}{text}{}", "é,".repeat(40), "\u{1f600}\n".repeat(40));
        for old in texts {
            for new in texts {
                check(old, new);
                check(&long(old), &long(new));
                check(&long(old), new);
                check(&long(old), &(long(new) + &long(old)));
            }
        }
        assert_eq!(check("same", "same"), []);
    }

    #[test]
    fn changes_far_apart_stay_small() {
        let old = lines(5000);
        let mut new = old.clone();
        new[10] = "  \"key10\": \"other\",\n".into();
        new.remove(2000);
        for i in 0..100 {
            new.insert(3000 + i, format!("  \"new{i}\": 0,\n"));
        }
        new[5050].push_str("  \"last\": 1,\n");
        let patch = check(&old.concat(), &new.concat());
        assert_eq!(patch.len(), 4, "{patch:?}");
        assert!(size(&patch) < 2000, "{}", size(&patch));
        // The same without lines.
        let flat = |lines: &[String]| lines.concat().replace('\n', "");
        let patch = check(&flat(&old), &flat(&new));
        assert!(size(&patch) < 2000, "{}", size(&patch));
    }

    /// Looking for what is equal must end, and then the rest is new.
    #[test]
    fn another_text_is_one_splice() {
        let other: String = (0..5000).map(|i| format!("other {i}\n")).collect();
        assert_eq!(check(&lines(5000).concat(), &other).len(), 1);
    }

    /// The log could be damaged, and then it has to say so instead of making up a text.
    #[test]
    fn a_patch_of_another_text_does_not_fit() {
        let splice = |at, cut| Splice {
            at,
            cut,
            put: "x".into(),
        };
        for bad in [
            vec![splice(4, 0)],
            vec![splice(0, 4)],
            vec![splice(1, usize::MAX)],
            // In the middle of a letter.
            vec![splice(2, 0)],
            vec![splice(0, 2)],
            // Not in order.
            vec![splice(3, 0), splice(0, 1)],
        ] {
            assert_eq!(apply("aé", &bad), None, "{bad:?}");
        }
        assert_eq!(apply("aé", &[splice(1, 2)]).as_deref(), Some("ax"));
    }
}
