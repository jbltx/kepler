use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize};

const MULTIPLIER: u64 = 6_364_136_223_846_793_005;

/// The bounds of [`Pcg32::next_int`] were not `-2^31 <= min < max <= 2^31`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidRange;

impl core::fmt::Display for InvalidRange {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("an integer range must satisfy -2^31 <= min < max <= 2^31")
    }
}

impl core::error::Error for InvalidRange {}

/// A random stream with the UGAS profile `ugas-pcg32-v1` (UGAS 9.5.1).
///
/// Keep it in the world, so that a snapshot saves it. Give each use its own stream: a draw added in
/// one place then doesn't change the results of another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pcg32 {
    state: u64,
    #[serde(deserialize_with = "odd")]
    increment: u64,
    draws: u64,
}

/// An even increment can make a stream repeat one word, and `next_int` never return.
fn odd<'de, D: Deserializer<'de>>(input: D) -> Result<u64, D::Error> {
    let increment = u64::deserialize(input)?;
    if increment & 1 == 1 {
        Ok(increment)
    } else {
        Err(D::Error::custom("the increment of a random stream is even"))
    }
}

impl Pcg32 {
    pub const PROFILE: &str = "ugas-pcg32-v1";

    /// `sub` picks one of 65,535 streams of a seed.
    ///
    /// # Panics
    /// If `sub` is 65535, which UGAS reserves.
    #[must_use]
    pub fn new(seed: u64, sub: u16) -> Self {
        assert!(sub != u16::MAX, "stream 65535 is reserved");
        let mut stream = Self {
            state: 0,
            increment: u64::from(sub) << 1 | 1,
            draws: 0,
        };
        stream.advance();
        stream.state = stream.state.wrapping_add(seed);
        stream.advance();
        stream
    }

    /// The saved parts of a stream. `None` if `increment` is even, which no stream has.
    #[must_use]
    pub fn from_parts(state: u64, increment: u64, draws: u64) -> Option<Self> {
        (increment & 1 == 1).then_some(Self {
            state,
            increment,
            draws,
        })
    }

    #[must_use]
    pub fn state(&self) -> u64 {
        self.state
    }

    #[must_use]
    pub fn increment(&self) -> u64 {
        self.increment
    }

    /// Raw words drawn so far, rejected ones included.
    #[must_use]
    pub fn draws(&self) -> u64 {
        self.draws
    }

    pub fn next_u32(&mut self) -> u32 {
        self.draws = self.draws.wrapping_add(1);
        self.advance()
    }

    /// In `[0, 1)`, a multiple of 2^-24.
    #[allow(clippy::cast_precision_loss)] // 24 bits fit exactly.
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / 16_777_216.0
    }

    /// In `[min, max)`, without bias.
    ///
    /// # Errors
    /// If the range is empty or exceeds 32-bit integers. Nothing is drawn then.
    pub fn next_int(&mut self, min: i64, max: i64) -> Result<i32, InvalidRange> {
        if min < i64::from(i32::MIN) || max > 1 << 31 || min >= max {
            return Err(InvalidRange);
        }
        let span = (max - min).unsigned_abs();
        let threshold = (1u64 << 32) % span;
        loop {
            let word = u64::from(self.next_u32());
            if word >= threshold {
                let value = min + i64::try_from(word % span).map_err(|_| InvalidRange)?;
                return i32::try_from(value).map_err(|_| InvalidRange);
            }
        }
    }

    /// Starts another stream from two words of this one.
    #[must_use]
    pub fn derive(&mut self) -> Self {
        let high = u64::from(self.next_u32());
        let low = u64::from(self.next_u32());
        Self::new(high << 32 | low, 0)
    }

    fn advance(&mut self) -> u32 {
        let old = self.state;
        self.state = old.wrapping_mul(MULTIPLIER).wrapping_add(self.increment);
        #[allow(clippy::cast_possible_truncation)] // PCG keeps the low 32 bits.
        let word = (((old >> 18) ^ old) >> 27) as u32;
        word.rotate_right((old >> 59) as u32)
    }
}

/// Expected values come from the UGAS text and its behavior corpus.
#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::value::SeqDeserializer;

    #[test]
    fn first_words() {
        let mut r = Pcg32::new(42, 54);
        let words = [
            0xa15c_02b7,
            0x7b47_f409,
            0xba1d_3330,
            0x83d2_f293,
            0xbfa4_784b,
            0xcbed_606e,
        ];
        assert_eq!(words.map(|_| r.next_u32()), words);
        assert_eq!(r.draws(), 6);
    }

    #[test]
    fn largest_seed_and_stream() {
        let mut r = Pcg32::new(u64::MAX, 65534);
        assert_eq!(
            (r.state(), r.increment()),
            (9_733_062_152_960_738_121, 131_069)
        );
        assert_eq!(r.next_u32(), 909_107_805);
        assert_eq!(r.next_f32().to_bits(), 0.941_393_5_f32.to_bits());
        assert_eq!(r.state(), 9_108_024_793_014_457_575);
    }

    #[test]
    fn integers_reject_words_below_the_threshold() {
        let mut r = Pcg32::new(42, 54);
        r.next_u32();
        assert_eq!(r.next_int(-1, 1 << 31), Ok(974_992_174));
        assert_eq!(r.draws(), 3);

        let mut r = Pcg32::new(42, 54);
        assert_eq!(r.next_int(i32::MIN.into(), 747_483_648), Ok(559_678_135));
        assert_eq!(r.next_int(i32::MIN.into(), 79_170_551), Ok(-79_170_551));
    }

    #[test]
    fn an_invalid_range_draws_nothing() {
        let mut r = Pcg32::new(1, 0);
        for (min, max) in [
            (0, 0),
            (5, 4),
            (i64::from(i32::MIN) - 1, 0),
            (0, (1 << 31) + 1),
        ] {
            assert_eq!(r.next_int(min, max), Err(InvalidRange));
        }
        assert_eq!(r.draws(), 0);
    }

    #[test]
    fn derived_stream() {
        let mut child = Pcg32::new(42, 54).derive();
        assert_eq!(child.state(), 17_821_600_792_126_741_443);
        assert_eq!(
            [child.next_u32(), child.next_u32()],
            [0xa99b_55cf, 0xc0f4_0d60]
        );
    }

    #[test]
    fn a_saved_stream_goes_on_and_an_even_increment_is_refused() {
        type Saved = serde::de::value::Error;
        let load = |parts: [u64; 3]| {
            Pcg32::deserialize(SeqDeserializer::<_, Saved>::new(parts.into_iter()))
        };
        let mut stream = Pcg32::new(42, 54);
        stream.next_u32();
        let (state, increment, draws) = (stream.state(), stream.increment(), stream.draws());
        assert_eq!(
            Pcg32::from_parts(state, increment, draws),
            Some(stream.clone())
        );
        assert_eq!(load([state, increment, draws]), Ok(stream));

        assert_eq!(Pcg32::from_parts(state, increment + 1, draws), None);
        let error = load([state, increment + 1, draws]).unwrap_err();
        assert!(error.to_string().contains("increment"), "{error}");
    }

    #[test]
    fn the_error_says_which_ranges_are_valid() {
        let error = Pcg32::new(1, 0).next_int(0, 0).unwrap_err();
        assert!(error.to_string().contains("-2^31 <= min < max <= 2^31"));
    }
}
