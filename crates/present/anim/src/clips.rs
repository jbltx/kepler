use crate::Model;

/// The ticks of the simulation in a second.
pub const TICKS_PER_SECOND: f32 = 60.0;

/// What a character does in the game, as far as its clip goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Doing {
    Idle,
    Walking,
    /// Walking fast. [`Doing::of`] never says it: the picture picks it from the speed, and a model
    /// without a run clip plays its walk.
    Running,
    Casting,
    Hit,
    Down,
    /// Getting up after [`Doing::Down`], as the hero does with a life left. [`Doing::of`] never
    /// says it: see [`Animator::rising`].
    Rising,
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
    /// The one that matters most: down, then hit, then casting, then walking. Walking stands for
    /// any speed: the picture may run instead.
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
        matches!(self, Self::Idle | Self::Walking | Self::Running)
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// The names of the clip for each [`Doing`]. The first one that a model has wins. A name matches
/// without regard to case, and also after the last `|`, as Blender writes `Armature|Walk`.
pub const CLIPS: [(Doing, &[&str]); 7] = [
    (Doing::Idle, &["idle"]),
    (Doing::Walking, &["walk", "run"]),
    (Doing::Running, &["run"]),
    (Doing::Casting, &["cast", "attack", "claw"]),
    (Doing::Hit, &["hit", "hurt"]),
    (Doing::Down, &["death", "die", "down"]),
    (Doing::Rising, &["rise", "stand-up", "get-up"]),
];

/// The clip of a model for each [`Doing`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clips {
    chosen: [Option<usize>; 7],
}

impl Clips {
    /// With the names of [`CLIPS`].
    #[must_use]
    pub fn new(model: &Model) -> Self {
        Self::with_names(model, &CLIPS)
    }

    #[must_use]
    pub fn with_names(model: &Model, names: &[(Doing, &[&str])]) -> Self {
        let mut chosen = [None; 7];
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
    /// pose. Without a run clip it plays its walk.
    #[must_use]
    pub fn get(&self, doing: Doing) -> Option<usize> {
        let mut chosen = self.chosen[doing.index()];
        if doing == Doing::Running {
            chosen = chosen.or(self.chosen[Doing::Walking.index()]);
        }
        chosen.or(self.chosen[Doing::Idle.index()])
    }

    /// Whether the model has a clip of its own for `doing`, without falling back to another.
    #[must_use]
    pub fn has(&self, doing: Doing) -> bool {
        self.chosen[doing.index()].is_some()
    }
}

fn matches(clip: &str, name: &str) -> bool {
    let last = clip.rsplit('|').next().unwrap_or(clip);
    [clip, last]
        .iter()
        .any(|c| c.trim().eq_ignore_ascii_case(name))
}

/// The clip of one character, the tick it began, and how far into it the character is. Only the
/// picture keeps it: it follows from the [`Doing`] of each tick, and nothing goes back into the game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Animator {
    doing: Doing,
    since: u64,
    /// The last tick of [`Animator::update`], the seconds of the clip then, and the seconds of the
    /// clip in each second of the game since.
    at: u64,
    seconds: f32,
    rate: f32,
}

impl Animator {
    #[must_use]
    pub fn new(doing: Doing, tick: u64) -> Self {
        Self {
            doing,
            since: tick,
            at: tick,
            seconds: 0.0,
            rate: 1.0,
        }
    }

    /// A clip starts again only when the [`Doing`] changes.
    pub fn update(&mut self, doing: Doing, tick: u64) {
        self.update_at_rate(doing, tick, 1.0);
    }

    /// As [`Animator::update`], and from `tick` on the clip plays `rate` seconds in each second of
    /// the game, as a walk does at the speed of the character. The clip goes on from where it is,
    /// so a new rate doesn't make it jump.
    pub fn update_at_rate(&mut self, doing: Doing, tick: u64, rate: f32) {
        if doing == self.doing {
            #[allow(clippy::cast_precision_loss)] // Ticks between two updates, a few.
            let ticks = tick.saturating_sub(self.at) as f32;
            self.seconds += ticks / TICKS_PER_SECOND * self.rate;
            self.at = self.at.max(tick);
        } else {
            *self = Self::new(doing, tick);
        }
        self.rate = if rate.is_finite() && rate > 0.0 {
            rate
        } else {
            1.0
        };
    }

    #[must_use]
    pub fn doing(&self) -> Doing {
        self.doing
    }

    /// `doing`, or [`Doing::Rising`] when the character just got up and would only stand: from
    /// [`Doing::Down`] until the clip of rising ends at `tick`. Anything else, such as a walk or a
    /// hit, ends it at once. A model without a clip of its own for rising stands at once.
    #[must_use]
    pub fn rising(&self, doing: Doing, model: &Model, clips: &Clips, tick: u64) -> Doing {
        if doing != Doing::Idle || !clips.has(Doing::Rising) {
            return doing;
        }
        match self.doing {
            Doing::Down => Doing::Rising,
            Doing::Rising => {
                let (clip, seconds) = self.time(model, clips, tick, 0.0);
                let length = clip.map_or(0.0, |c| model.clips[c].seconds);
                if seconds < length {
                    Doing::Rising
                } else {
                    doing
                }
            }
            _ => doing,
        }
    }

    /// The clip, and the time in it at `tick` and `part` of the next one. A loop starts again at
    /// its end, the others hold it.
    #[must_use]
    pub fn time(&self, model: &Model, clips: &Clips, tick: u64, part: f32) -> (Option<usize>, f32) {
        let clip = clips.get(self.doing);
        // Before the clip began it is at its start.
        let tick = tick.max(self.since);
        #[allow(clippy::cast_precision_loss)] // Far fewer ticks than 2^24 from the last update.
        let ticks = if tick >= self.at {
            (tick - self.at) as f32
        } else {
            -((self.at - tick) as f32)
        } + part;
        let seconds = self.seconds + ticks / TICKS_PER_SECOND * self.rate;
        let length = clip.map_or(0.0, |c| model.clips[c].seconds);
        let seconds = if self.doing.loops() && length > 0.0 {
            // `%` on floats is exact.
            let s = seconds % length;
            if s < 0.0 { s + length } else { s }
        } else {
            kepler_math::f32::clamp(seconds, 0.0, length)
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
    fn only_idle_walking_and_running_loop() {
        let loops: Vec<_> = CLIPS.iter().map(|(d, _)| d.loops()).collect();
        assert_eq!(loops, [true, true, true, false, false, false, false]);
    }
}
