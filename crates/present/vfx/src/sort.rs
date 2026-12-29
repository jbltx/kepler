//! A bitonic sort, the network that the graphics card runs: the same pairs are compared whatever
//! the keys, so each pass is one dispatch with no branches that wait for each other.

/// The `(j, k)` of each pass for `n` items, a power of two: pass `(j, k)` compares item `i` with
/// item `i ^ j`, ascending where `i & k` is 0.
#[must_use]
pub fn passes(n: u32) -> Vec<[u32; 2]> {
    let mut out = vec![];
    let mut k = 2;
    while k <= n {
        let mut j = k / 2;
        while j > 0 {
            out.push([j, k]);
            j /= 2;
        }
        k *= 2;
    }
    out
}

/// What the shader does, on the CPU: sorts `items` by their first number. Its length is a power
/// of two.
pub fn sort(items: &mut [[u32; 2]]) {
    #[allow(clippy::cast_possible_truncation)] // At most a million.
    let n = items.len() as u32;
    for [j, k] in passes(n) {
        for i in 0..n {
            let l = i ^ j;
            if l <= i {
                continue;
            }
            let (a, b) = (items[i as usize], items[l as usize]);
            let up = i & k == 0;
            if (a[0] > b[0]) == up {
                items[i as usize] = b;
                items[l as usize] = a;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::hash;

    #[test]
    fn the_network_sorts_any_keys() {
        for n in [1, 2, 4, 64, 1024] {
            let mut items: Vec<[u32; 2]> = (0..n).map(|i| [hash(i) % 97, i]).collect();
            sort(&mut items);
            assert!(items.windows(2).all(|w| w[0][0] <= w[1][0]), "{n}");
            let mut seen: Vec<u32> = items.iter().map(|i| i[1]).collect();
            seen.sort_unstable();
            assert_eq!(seen, (0..n).collect::<Vec<_>>(), "each item once");
        }
    }

    #[test]
    fn passes_grow_as_the_square_of_the_log() {
        assert!(passes(1).is_empty());
        assert_eq!(passes(4), vec![[1, 2], [2, 4], [1, 4]]);
        assert_eq!(passes(1 << 20).len(), 20 * 21 / 2);
    }
}
