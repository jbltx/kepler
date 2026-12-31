//! What the player sees of its own character after a correction: where it was shown, moving
//! towards where it is, a little each frame.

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

#[cfg(test)]
mod tests {
    use super::*;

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
