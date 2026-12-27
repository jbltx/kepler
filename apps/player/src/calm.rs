use std::time::Duration;
use web_time::Instant;

/// A trackpad goes on sending wheel events for a moment after the fingers lift. They stop after
/// less than this, or come further apart.
const QUIET: Duration = Duration::from_millis(200);

/// Keeps the zoom where C put it, while a scroll from before still coasts. The zoom works again
/// after no wheel or pinch event came for a while.
#[derive(Default)]
pub struct Calm {
    /// The last time that something wanted to zoom since C, while we still wait.
    since: Option<Instant>,
}

impl Calm {
    /// C put the camera back at this time.
    pub fn reset(&mut self, now: Instant) {
        self.since = Some(now);
    }

    /// Whether a wheel or pinch event at this time may zoom.
    pub fn zooms(&mut self, now: Instant) -> bool {
        let Some(since) = self.since else {
            return true;
        };
        if now.saturating_duration_since(since) >= QUIET {
            self.since = None;
            return true;
        }
        // The scroll goes on, so the wait starts again.
        self.since = Some(now);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{follow::Follow, show::Controls};
    use kepler_arena::{DOCUMENTS, Setup};

    fn follow() -> Follow {
        Follow::new(&Setup::from_texts(&DOCUMENTS).unwrap())
    }

    /// What the window does with a wheel event.
    fn wheel(calm: &mut Calm, follow: &mut Follow, now: Instant) {
        if calm.zooms(now) {
            follow.zoom(1.0);
        }
    }

    fn distance(follow: &Follow) -> f32 {
        let view = follow.view();
        (view.eye - view.target).length()
    }

    #[test]
    fn a_coasting_scroll_does_not_undo_c() {
        let (mut calm, mut follow) = (Calm::default(), follow());
        let start = Instant::now();
        let back = distance(&follow);
        follow.zoom(-3.0);
        follow.reset();
        calm.reset(start);
        // Longer than QUIET in all, but never a pause of QUIET.
        for ms in (10..=500).step_by(50) {
            wheel(&mut calm, &mut follow, start + Duration::from_millis(ms));
        }
        assert_eq!(distance(&follow).to_bits(), back.to_bits());
    }

    #[test]
    fn a_scroll_after_a_pause_zooms() {
        let (mut calm, mut follow) = (Calm::default(), follow());
        let start = Instant::now();
        let back = distance(&follow);
        calm.reset(start);
        wheel(&mut calm, &mut follow, start + Duration::from_millis(50));
        assert_eq!(distance(&follow).to_bits(), back.to_bits());
        wheel(
            &mut calm,
            &mut follow,
            start + Duration::from_millis(50) + QUIET,
        );
        let nearer = distance(&follow);
        assert!(nearer < back, "{nearer} < {back}");
        // And the next ones too, however close.
        wheel(
            &mut calm,
            &mut follow,
            start + Duration::from_millis(60) + QUIET,
        );
        assert!(distance(&follow) < nearer);
    }

    #[test]
    fn without_c_every_scroll_zooms() {
        let (mut calm, mut follow) = (Calm::default(), follow());
        let start = Instant::now();
        let mut last = distance(&follow);
        for ms in 0..5 {
            wheel(&mut calm, &mut follow, start + Duration::from_millis(ms));
            let now = distance(&follow);
            assert!(now < last, "{ms}: {now} < {last}");
            last = now;
        }
    }
}
