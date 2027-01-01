//! How a system tells the engine that the session reset or ended, in terms that fit any game. A
//! runtime reads both, and a HUD shows them, without knowing the game.

use alloc::{string::String, vec::Vec};

use crate::system::{Access, Tick, resource};

/// The outcome of the session, such as a win: `[]` for none, or `[n, player 1, … player n, the
/// bytes of the label]`. Declare it in [`crate::System::WRITES`] to use [`Tick::set_outcome`].
pub const OUTCOME: Access = resource("session.outcome");

/// How many times the world started again: `[count]`. Declare it in [`crate::System::WRITES`] to use
/// [`Tick::reset`].
pub const RESETS: Access = resource("session.resets");

/// The longest label of an outcome, in bytes.
pub const MAX_LABEL: usize = 64;

/// The label no outcome may have: a HUD gives the flag `session.outcome.mine` only to the players
/// an outcome is for, so a label can't name it for everyone.
pub const MINE: &str = "mine";

/// The most resets a session counts. Each count up to it is exact in an `f64`, and so is the next.
pub const MAX_RESETS: u64 = (1 << 53) - 1;

impl Tick<'_> {
    /// Sets the outcome, such as `won`, for these players. No players means all of them. It stays
    /// until a system sets another or clears it, also through a reset.
    ///
    /// # Panics
    /// If the label is empty, longer than [`MAX_LABEL`] or [`MINE`]: the call fails and changes
    /// nothing.
    pub fn set_outcome(&mut self, label: &str, players: &[u32]) {
        assert!(
            !label.is_empty() && label.len() <= MAX_LABEL,
            "an outcome's label has 1 to {MAX_LABEL} bytes"
        );
        assert!(label != MINE, "an outcome's label can't be {MINE}");
        let mut value = Vec::with_capacity(1 + players.len() + label.len());
        value.push(f64::from(u32::try_from(players.len()).unwrap_or(u32::MAX)));
        value.extend(players.iter().map(|p| f64::from(*p)));
        value.extend(label.bytes().map(f64::from));
        self.set_resource(OUTCOME.name(), &value);
    }

    /// No outcome, such as when a new round starts.
    pub fn clear_outcome(&mut self) {
        self.set_resource(OUTCOME.name(), &[]);
    }

    /// The outcome and its players, if a system set one.
    #[must_use]
    pub fn outcome(&self) -> Option<(String, Vec<u32>)> {
        decode(&self.resource(OUTCOME.name()))
    }

    /// Says that the world started again. The system puts the world back itself: this counts it.
    ///
    /// # Panics
    /// After [`MAX_RESETS`] resets: the call fails and changes nothing.
    pub fn reset(&mut self) {
        let resets = self.resets();
        assert!(
            resets < MAX_RESETS,
            "a session counts {MAX_RESETS} resets at most"
        );
        self.set_resource(RESETS.name(), &[(resets + 1) as f64]);
    }

    /// How many times the world started again.
    #[must_use]
    pub fn resets(&self) -> u64 {
        let value = self.resource(RESETS.name());
        // The runtime keeps it a whole number up to `MAX_RESETS`.
        value.first().map_or(0, |count| *count as u64)
    }
}

/// The label and the players of an outcome, or `None` for no outcome or a value that isn't one.
#[must_use]
pub fn decode(value: &[f64]) -> Option<(String, Vec<u32>)> {
    let whole = |n: f64, below: f64| (n >= 0.0 && n < below && n == (n as u64) as f64).then_some(n);
    let (count, rest) = value.split_first()?;
    let count = whole(*count, f64::from(u32::MAX))? as usize;
    if rest.len() <= count {
        return None;
    }
    let (players, label) = rest.split_at(count);
    let players = players
        .iter()
        .map(|p| whole(*p, f64::from(u32::MAX)).map(|p| p as u32))
        .collect::<Option<Vec<_>>>()?;
    let bytes = label
        .iter()
        .map(|b| whole(*b, 256.0).map(|b| b as u8))
        .collect::<Option<Vec<_>>>()?;
    if bytes.len() > MAX_LABEL {
        return None;
    }
    let label = String::from_utf8(bytes).ok()?;
    (label != MINE).then_some((label, players))
}

#[cfg(test)]
mod tests {
    use super::decode;
    use alloc::{string::ToString, vec, vec::Vec};

    #[test]
    fn an_outcome_reads_back_and_junk_reads_as_none() {
        let won: Vec<f64> = [2.0, 0.0, 3.0]
            .into_iter()
            .chain("won".bytes().map(f64::from))
            .collect();
        assert_eq!(decode(&won), Some(("won".to_string(), vec![0, 3])));
        assert_eq!(decode(&[0.0, 104.0]), Some(("h".to_string(), vec![])));
        for junk in [
            vec![],
            vec![0.0],
            vec![1.0, 0.0],
            vec![0.5, 104.0],
            vec![-1.0, 104.0],
            vec![0.0, 256.0],
            vec![0.0, 255.0],
            vec![1.0, f64::NAN, 104.0],
            vec![0.0; 66],
            [1.0, 0.0]
                .into_iter()
                .chain("mine".bytes().map(f64::from))
                .collect(),
        ] {
            assert_eq!(decode(&junk), None, "{junk:?}");
        }
    }
}
