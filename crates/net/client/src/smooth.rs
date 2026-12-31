//! What the player sees of its own character after a correction: where it was shown, moving
//! towards where it is, a little each frame. And where it sees the others: in the past, on the way
//! between two snapshots of the server.

use std::collections::BTreeMap;

/// How a correction of the client's own character is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Smoothing {
    /// The share of what is left of a correction that each frame shows.
    pub rate: f32,
    /// The most that a frame shows of a correction, in the game's units of distance. So the
    /// character never jumps by more than its own motion and this.
    pub step: f32,
    /// A correction longer than this is shown at once, such as a respawn the client didn't
    /// predict: sliding there would show the character where it never was.
    pub snap: f32,
}

impl Smoothing {
    /// A fifth of the correction a frame, at most 5 cm, and 3 m or more at once.
    pub const DEFAULT: Smoothing = Smoothing {
        rate: 0.2,
        step: 0.05,
        snap: 3.0,
    };

    /// Every correction at once: what the client predicts is what it shows.
    pub const NONE: Smoothing = Smoothing {
        rate: 1.0,
        step: f32::INFINITY,
        snap: 0.0,
    };
}

impl Default for Smoothing {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// How far the shown character is from the predicted one. A client that runs its own prediction,
/// such as the player, shows its corrections with it as the [`Predictor`](crate::Predictor) does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Offset(pub [f32; 3]);

impl Offset {
    #[must_use]
    pub fn length(self) -> f32 {
        let [x, y, z] = self.0;
        (x * x + y * y + z * z).sqrt()
    }

    /// The prediction moved from `before` to `after` without the character moving: the offset
    /// takes that up, so the character is shown where it was.
    pub fn correct(&mut self, smoothing: &Smoothing, before: [f32; 3], after: [f32; 3]) {
        let moved = Offset(std::array::from_fn(|i| self.0[i] + before[i] - after[i]));
        // Also drops a NaN, which `<=` refuses.
        *self = if moved.length() <= smoothing.snap {
            moved
        } else {
            Offset::default()
        };
    }

    /// One frame: shows a share of what is left, at most `step`.
    pub fn frame(&mut self, smoothing: &Smoothing) {
        let length = self.length();
        // Below a micrometre, what is left shows as nothing.
        if length <= 1e-6 {
            *self = Offset::default();
            return;
        }
        let shown = (length * smoothing.rate).min(smoothing.step);
        let keep = ((length - shown) / length).clamp(0.0, 1.0);
        self.0 = self.0.map(|v| v * keep);
    }

    /// Where to show the character that is predicted at `position`.
    #[must_use]
    pub fn shown(self, position: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| position[i] + self.0[i])
    }
}

/// Where a client that predicts its own character shows the others: slightly in the past, on the
/// way from where they were shown when the newest snapshot of the server came to where they are in
/// it. The way takes as long as the ticks between that snapshot and the one before.
///
/// The others are never predicted. A predicted one would react to a move of the client's own
/// character that the server then refuses, and go back. This view shows only what the server ran.
#[derive(Clone, Debug)]
pub struct Delayed<K> {
    /// Where each one was shown when the newest snapshot came.
    from: BTreeMap<K, [f32; 3]>,
    /// The tick of the newest snapshot, and where each one is in it.
    newest: Option<(u64, BTreeMap<K, [f32; 3]>)>,
    /// How many ticks the way takes.
    gap: u64,
    /// The time since the newest snapshot came, in ticks. At most `gap`.
    since: f32,
}

impl<K> Default for Delayed<K> {
    fn default() -> Self {
        Delayed {
            from: BTreeMap::new(),
            newest: None,
            gap: 1,
            since: 0.0,
        }
    }
}

impl<K: Ord + Clone> Delayed<K> {
    /// The server's snapshot of `tick`, and where each one is in it. One that isn't newer than the
    /// newest changes nothing.
    pub fn snapshot(&mut self, tick: u64, places: BTreeMap<K, [f32; 3]>) {
        let gap = match &self.newest {
            Some((newest, _)) if tick <= *newest => return,
            Some((newest, _)) => tick - newest,
            None => 1,
        };
        self.from = places
            .keys()
            .filter_map(|key| Some((key.clone(), self.at(key)?)))
            .collect();
        self.newest = Some((tick, places));
        self.gap = gap;
        self.since = 0.0;
    }

    /// This many ticks of time went by.
    #[allow(clippy::cast_precision_loss)] // A gap of 2^24 ticks is more than three days.
    pub fn advance(&mut self, ticks: f32) {
        // Also drops a NaN, which `max` ignores.
        self.since = (self.since + ticks.max(0.0)).min(self.gap as f32);
    }

    /// Where to show this one now. `None` if the newest snapshot doesn't have it, such as one that
    /// only the client's prediction made.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // As in `advance`.
    pub fn at(&self, key: &K) -> Option<[f32; 3]> {
        let (_, places) = self.newest.as_ref()?;
        let to = *places.get(key)?;
        let part = self.since / self.gap as f32;
        // Something new has no place to come from.
        match self.from.get(key) {
            Some(from) if part < 1.0 => {
                Some(std::array::from_fn(|i| from[i] + (to[i] - from[i]) * part))
            }
            _ => Some(to),
        }
    }

    /// How far this one is shown to move in a tick of time now: along the way to the newest
    /// snapshot, and not at all once it is there. `None` as for [`at`](Self::at). It doesn't
    /// depend on how often the client draws, so a frame rate never changes how fast one walks.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // As in `advance`.
    pub fn velocity(&self, key: &K) -> Option<[f32; 3]> {
        let (_, places) = self.newest.as_ref()?;
        let to = *places.get(key)?;
        let gap = self.gap as f32;
        match self.from.get(key) {
            Some(from) if self.since < gap => {
                Some(std::array::from_fn(|i| (to[i] - from[i]) / gap))
            }
            _ => Some([0.0; 3]),
        }
    }

    /// The tick of the newest snapshot.
    #[must_use]
    pub fn tick(&self) -> Option<u64> {
        self.newest.as_ref().map(|(tick, _)| *tick)
    }

    /// Forgets every snapshot, such as when the client stops predicting.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_others_go_the_way_between_two_snapshots() {
        let mut delayed = Delayed::default();
        assert_eq!(delayed.at(&1), None);
        delayed.snapshot(10, BTreeMap::from([(1, [0.0, 0.0, 0.0])]));
        // The first has no way to come from.
        assert_eq!(delayed.at(&1), Some([0.0, 0.0, 0.0]));
        delayed.snapshot(14, BTreeMap::from([(1, [4.0, 0.0, 0.0]), (2, [9.0; 3])]));
        assert_eq!(delayed.at(&1), Some([0.0, 0.0, 0.0]));
        assert_eq!(delayed.at(&2), Some([9.0; 3]), "a new one is where it is");
        delayed.advance(1.0);
        assert_eq!(delayed.at(&1), Some([1.0, 0.0, 0.0]));
        delayed.advance(10.0);
        assert_eq!(
            delayed.at(&1),
            Some([4.0, 0.0, 0.0]),
            "never past the newest"
        );
        // An older one changes nothing.
        delayed.snapshot(12, BTreeMap::from([(1, [-5.0; 3])]));
        assert_eq!(
            (delayed.tick(), delayed.at(&1)),
            (Some(14), Some([4.0, 0.0, 0.0]))
        );
    }

    #[test]
    fn the_speed_on_the_way_doesnt_depend_on_the_frames() {
        let mut delayed = Delayed::default();
        delayed.snapshot(10, BTreeMap::from([(1, [0.0; 3])]));
        assert_eq!(delayed.velocity(&1), Some([0.0; 3]), "nowhere to come from");
        assert_eq!(delayed.velocity(&2), None);
        delayed.snapshot(14, BTreeMap::from([(1, [4.0, 0.0, 8.0]), (2, [9.0; 3])]));
        assert_eq!(delayed.velocity(&2), Some([0.0; 3]), "a new one stands");
        for step in [0.5, 2.0, 0.25] {
            assert_eq!(delayed.velocity(&1), Some([1.0, 0.0, 2.0]));
            delayed.advance(step);
        }
        delayed.advance(1.25);
        assert_eq!(delayed.velocity(&1), Some([0.0; 3]), "there");
    }

    #[test]
    fn a_snapshot_that_comes_early_goes_on_from_where_it_was_shown() {
        let mut delayed = Delayed::default();
        delayed.snapshot(0, BTreeMap::from([(1, [0.0; 3])]));
        delayed.snapshot(2, BTreeMap::from([(1, [2.0, 0.0, 0.0])]));
        delayed.advance(1.0);
        delayed.snapshot(3, BTreeMap::from([(1, [3.0, 0.0, 0.0])]));
        assert_eq!(delayed.at(&1), Some([1.0, 0.0, 0.0]), "no jump");
        delayed.advance(0.5);
        assert_eq!(delayed.at(&1), Some([2.0, 0.0, 0.0]));
        delayed.advance(f32::NAN);
        assert_eq!(delayed.at(&1), Some([2.0, 0.0, 0.0]));
        delayed.clear();
        assert_eq!(delayed.at(&1), None);
    }

    #[test]
    fn a_correction_is_shown_a_step_at_a_time() {
        let smoothing = Smoothing::DEFAULT;
        let mut offset = Offset::default();
        offset.correct(&smoothing, [1.0, 0.0, 0.0], [0.0, 0.0, 0.0]);
        assert_eq!(offset.shown([0.0; 3]), [1.0, 0.0, 0.0]);
        let mut frames = 0;
        let mut last = offset.length();
        while offset != Offset::default() {
            offset.frame(&smoothing);
            let now = offset.length();
            assert!(last - now <= smoothing.step + 1e-6, "{last} to {now}");
            last = now;
            frames += 1;
            assert!(frames < 200);
        }
        // 20 frames of the whole step, then a fifth of what is left each.
        assert!(frames > 20, "{frames}");
    }

    #[test]
    fn corrections_add_up_and_a_long_one_snaps() {
        let smoothing = Smoothing::DEFAULT;
        let mut offset = Offset::default();
        offset.correct(&smoothing, [0.0, 0.0, 2.0], [0.0, 0.0, 0.0]);
        offset.correct(&smoothing, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        assert_eq!(offset, Offset([0.0, 0.0, 1.0]));
        offset.correct(&smoothing, [5.0, 0.0, 0.0], [0.0, 0.0, 0.0]);
        assert_eq!(offset, Offset::default());
        offset.correct(&smoothing, [f32::NAN, 0.0, 0.0], [0.0, 0.0, 0.0]);
        assert_eq!(offset, Offset::default());
    }

    #[test]
    fn none_shows_every_correction_at_once() {
        let mut offset = Offset::default();
        offset.correct(&Smoothing::NONE, [0.1, 0.0, 0.0], [0.0, 0.0, 0.0]);
        assert_eq!(offset, Offset::default());
        let mut offset = Offset([0.5, 0.0, 0.0]);
        offset.frame(&Smoothing::NONE);
        assert_eq!(offset, Offset::default());
    }
}
