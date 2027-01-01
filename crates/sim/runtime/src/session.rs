//! What the project's systems say about the session, in terms that fit any game: how many times
//! the world started again, and an outcome with the players it's for. Both are resources of the
//! world, so a snapshot and a replay hold them, and a HUD reads them without knowing the game.

use crate::MAX_PLAYERS;

/// The resource of the outcome. `kepler_sdk::session` writes it.
pub const OUTCOME: &str = "session.outcome";
/// The resource of the count of resets.
pub const RESETS: &str = "session.resets";

/// An outcome of the session, as a system set it, such as `won` for player 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub label: String,
    /// In the order the system gave. None means every player.
    pub players: Vec<u32>,
}

impl Outcome {
    /// Whether the outcome is for this player.
    #[must_use]
    pub fn is_for(&self, player: u32) -> bool {
        self.players.is_empty() || self.players.contains(&player)
    }
}

/// How the session stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// How many times the world started again.
    pub resets: u64,
    pub outcome: Option<Outcome>,
}

impl Session {
    /// The numbers that a HUD may name.
    pub const NUMBERS: &[&str] = &[RESETS];

    /// The numbers, by their names in [`Session::NUMBERS`].
    #[must_use]
    pub fn numbers(&self) -> Vec<(&'static str, f64)> {
        // Exact: the count is at most `MAX_RESETS`.
        vec![(RESETS, self.resets as f64)]
    }

    /// The flags that hold, for the HUD of `viewer`: `session.outcome` while there is one,
    /// `session.outcome.<label>` for its label, and `session.outcome.mine` if it is for the viewer.
    #[must_use]
    pub fn flags(&self, viewer: Option<u32>) -> Vec<String> {
        let Some(outcome) = &self.outcome else {
            return vec![];
        };
        let mut flags = vec![OUTCOME.to_owned(), format!("{OUTCOME}.{}", outcome.label)];
        if viewer.is_some_and(|player| outcome.is_for(player)) {
            flags.push(format!("{OUTCOME}.{}", kepler_sdk::session::MINE));
        }
        flags
    }
}

/// Why a value of a session's resource is wrong.
pub(crate) fn check(name: &str, value: &[f64]) -> Result<(), String> {
    match name {
        OUTCOME if value.is_empty() => Ok(()),
        OUTCOME => {
            let (_, players) = kepler_sdk::session::decode(value)
                .ok_or_else(|| format!("{OUTCOME} isn't an outcome: {value:?}"))?;
            match players.iter().find(|p| **p >= MAX_PLAYERS) {
                Some(player) => Err(format!("{OUTCOME} is for player {player}, who can't play")),
                None => Ok(()),
            }
        }
        RESETS => match value {
            [] => Ok(()),
            [count]
                if *count >= 0.0
                    && count.fract() == 0.0
                    && *count <= kepler_sdk::session::MAX_RESETS as f64 =>
            {
                Ok(())
            }
            _ => Err(format!("{RESETS} isn't a count: {value:?}")),
        },
        _ => Ok(()),
    }
}

/// Reads the session from the world's values, if the systems declare them. A wrong value reads as
/// none: the tick that wrote it said so.
pub(crate) fn read(values: impl Fn(&str) -> Option<Vec<f64>>) -> Session {
    let resets = values(RESETS)
        .filter(|v| check(RESETS, v).is_ok())
        .and_then(|v| v.first().copied())
        .map_or(0, |count| count as u64);
    let outcome = values(OUTCOME)
        .filter(|v| check(OUTCOME, v).is_ok())
        .and_then(|v| kepler_sdk::session::decode(&v))
        .map(|(label, players)| Outcome { label, players });
    Session { resets, outcome }
}
