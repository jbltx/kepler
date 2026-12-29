//! SplitMix64: small, fast, and the same bits on every platform. Its period, 2^64, is far more than
//! one run draws.

/// A seeded stream of random numbers.
#[derive(Clone, Debug)]
pub(crate) struct Rng(u64);

impl Rng {
    /// A stream of its own for each `(seed, stream)`, so that one impairment drawing more or fewer
    /// numbers changes nothing for the others.
    pub(crate) fn new(seed: u64, stream: u64) -> Self {
        let mut mixer = Rng(seed);
        let base = mixer.next();
        Rng(base ^ Rng(stream).next())
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number in `0..n`, or 0 if `n` is 0. A multiply instead of `%` keeps it unbiased enough
    /// for a simulator, without a loop.
    pub(crate) fn below(&mut self, n: u64) -> u64 {
        ((u128::from(self.next()) * u128::from(n)) >> 64) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_numbers_stay_the_same() {
        // A replay of a failing run needs these exact numbers on every platform and every build.
        let mut rng = Rng(0);
        assert_eq!(rng.next(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(rng.next(), 0x6E78_9E6A_A1B9_65F4);
        let mut stream = Rng::new(7, 1);
        let first = stream.next();
        assert_eq!(Rng::new(7, 1).next(), first);
        assert_ne!(Rng::new(7, 2).next(), first);
        assert_ne!(Rng::new(8, 1).next(), first);
    }

    #[test]
    fn below_stays_in_range() {
        let mut rng = Rng::new(3, 0);
        assert_eq!(rng.below(0), 0);
        let mut seen = [false; 5];
        for _ in 0..200 {
            let n = rng.below(5);
            assert!(n < 5);
            seen[n as usize] = true;
        }
        assert_eq!(seen, [true; 5]);
    }
}
