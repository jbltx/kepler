use crate::Model;

/// The ticks of the simulation in a second.
const TICKS_PER_SECOND: f32 = 60.0;

/// What a character does in the game, as far as its clip goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Doing {
    Idle,
    Walking,
    Casting,
    Hit,
    Down,
}

/// What the picture knows about a character, from its state and the ticks before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Signs {
    pub is_down: bool,
    /// It lost Health a moment ago.
    pub was_hit: bool,
    pub is_casting: bool,
    pub is_moving: bool,
}

impl Doing {
    /// The one that matters most: down, then hit, then casting, then walking.
    #[must_use]
    pub fn of(signs: Signs) -> Self {
        if signs.is_down {
            Self::Down
        } else if signs.was_hit {
            Self::Hit
        } else if signs.is_casting {
            Self::Casting
        } else if signs.is_moving {
            Self::Walking
        } else {
            Self::Idle
        }
    }

    /// Whether its clip starts again at its end. The others hold their last pose.
    #[must_use]
    pub fn loops(self) -> bool {
        matches!(self, Self::Idle | Self::Walking)
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// The names of the clip for each [`Doing`]. The first one that a model has wins. A name matches
/// without regard to case, and also after the last `|`, as Blender writes `Armature|Walk`.
pub const CLIPS: [(Doing, &[&str]); 5] = [
    (Doing::Idle, &["idle"]),
    (Doing::Walking, &["walk", "run"]),
    (Doing::Casting, &["cast", "attack", "claw"]),
    (Doing::Hit, &["hit", "hurt"]),
    (Doing::Down, &["death", "die", "down"]),
];

/// The clip of a model for each [`Doing`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clips {
    chosen: [Option<usize>; 5],
}

impl Clips {
    /// With the names of [`CLIPS`].
    #[must_use]
    pub fn new(model: &Model) -> Self {
        Self::with_names(model, &CLIPS)
    }

    #[must_use]
    pub fn with_names(model: &Model, names: &[(Doing, &[&str])]) -> Self {
        let mut chosen = [None; 5];
        for (doing, names) in names {
            chosen[doing.index()] = names.iter().find_map(|name| {
                model
                    .clips
                    .iter()
                    .position(|clip| matches(&clip.name, name))
            });
        }
        Self { chosen }
    }

    /// The clip for `doing`. A model without one plays its idle clip, and without that its rest
    /// pose.
    #[must_use]
    pub fn get(&self, doing: Doing) -> Option<usize> {
        self.chosen[doing.index()].or(self.chosen[Doing::Idle.index()])
    }
}

fn matches(clip: &str, name: &str) -> bool {
    let last = clip.rsplit('|').next().unwrap_or(clip);
    [clip, last]
        .iter()
        .any(|c| c.trim().eq_ignore_ascii_case(name))
}

/// The clip of one character, and the tick it began. Only the picture keeps it: it follows from
/// the [`Doing`] of each tick, and nothing goes back into the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Animator {
    doing: Doing,
    since: u64,
}

impl Animator {
    #[must_use]
    pub fn new(doing: Doing, tick: u64) -> Self {
        Self { doing, since: tick }
    }

    /// A clip starts again only when the [`Doing`] changes.
    pub fn update(&mut self, doing: Doing, tick: u64) {
        if doing != self.doing {
            *self = Self::new(doing, tick);
        }
    }

    #[must_use]
    pub fn doing(&self) -> Doing {
        self.doing
    }

    /// The clip, and the time in it at `tick` and `part` of the next one. A loop starts again at
    /// its end, the others hold it.
    #[must_use]
    pub fn time(&self, model: &Model, clips: &Clips, tick: u64, part: f32) -> (Option<usize>, f32) {
        let clip = clips.get(self.doing);
        #[allow(clippy::cast_precision_loss)] // Far fewer ticks than 2^24 in one clip.
        let seconds = (tick.saturating_sub(self.since) as f32 + part) / TICKS_PER_SECOND;
        let length = clip.map_or(0.0, |c| model.clips[c].seconds);
        let seconds = if self.doing.loops() && length > 0.0 {
            // `%` on floats is exact.
            seconds % length
        } else {
            seconds.min(length)
        };
        (clip, seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_matters_most_wins() {
        let all = Signs {
            is_down: true,
            was_hit: true,
            is_casting: true,
            is_moving: true,
        };
        assert_eq!(Doing::of(all), Doing::Down);
        let all = Signs {
            is_down: false,
            ..all
        };
        assert_eq!(Doing::of(all), Doing::Hit);
        let all = Signs {
            was_hit: false,
            ..all
        };
        assert_eq!(Doing::of(all), Doing::Casting);
        let all = Signs {
            is_casting: false,
            ..all
        };
        assert_eq!(Doing::of(all), Doing::Walking);
        assert_eq!(Doing::of(Signs::default()), Doing::Idle);
    }

    #[test]
    fn a_name_matches_without_case_and_after_the_armature() {
        assert!(matches("Walk", "walk"));
        assert!(matches("Armature|Walk", "walk"));
        assert!(matches(" idle ", "idle"));
        assert!(!matches("Walking", "walk"));
        assert!(!matches("Walk|Armature", "walk"));
    }

    #[test]
    fn only_idle_and_walking_loop() {
        let loops: Vec<_> = CLIPS.iter().map(|(d, _)| d.loops()).collect();
        assert_eq!(loops, [true, true, false, false, false]);
    }
}
