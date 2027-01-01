use crate::{remap::Remaps, show::Controls};
use kepler_arena::{Arena, Input, Keys, Setup};
use kepler_input::{Mapping, Mode};
use kepler_math::{Quat, Vec3};
use kepler_render::View;
use std::time::Duration;

/// From the target to the eye: 53 degrees up. The camera never turns, so that forward is always up
/// in the picture. These have length one.
pub const TO_EYE: Vec3 = Vec3::new(0.0, 0.8, 0.6);
/// Right and up in the picture.
pub const RIGHT: Vec3 = Vec3::X;
pub const UP: Vec3 = Vec3::new(0.0, 0.6, -0.8);

/// The hero is a bit above the middle of the picture, so that the lava is in the first one.
const AHEAD: Vec3 = Vec3::new(0.0, 0.0, 2.0);

const DISTANCE: f32 = 23.0;
const NEAREST: f32 = 8.0;
const FURTHEST: f32 = 45.0;
/// Each time this many seconds pass, about two thirds of the way to the target are done.
const LAG: f32 = 0.15;

/// The rotation of something flat that faces the camera, if its front is along Z.
pub fn facing() -> Quat {
    Quat::from_axis_angle(Vec3::X, -TO_EYE.y.asin())
}

/// The name that the player's keys of this sample are kept under.
pub const KEPT: &str = <Arena as kepler_replay::Game>::NAME;

/// The keys of the documents.
pub fn mapping(setup: &Setup) -> Mapping {
    Mapping::from_value(setup.input_mapping()).expect("the setup checked it")
}

/// The keys that the player changed in the last run.
pub fn kept(setup: &Setup) -> Remaps {
    Remaps::kept(mapping(setup), KEPT)
}

/// A camera that goes with the hero, and the keys of the documents.
pub struct Follow {
    keys: Keys,
    /// Where the keys walk now, as the last [`Input::Move`] said.
    walk: [f32; 2],
    remaps: Remaps,
    target: Vec3,
    distance: f32,
}

impl Follow {
    /// With the keys of the documents.
    pub fn new(setup: &Setup) -> Self {
        Self::with_remaps(setup, Remaps::new(mapping(setup)))
    }

    /// With the keys that the player changed.
    pub fn with_remaps(setup: &Setup, remaps: Remaps) -> Self {
        let mut keys = Keys::new(setup);
        keys.rebind(|action, key| remaps.key(action, key));
        Self {
            keys,
            walk: [0.0; 2],
            remaps,
            target: Vec3::ZERO,
            distance: DISTANCE,
        }
    }

    /// The keys of now, for a menu of keys.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the key menu of the game UI (#325) reads it")
    )]
    pub fn remaps(&self) -> &Remaps {
        &self.remaps
    }

    /// Changes a key while the game runs, and keeps it for the next run. The binding lets go first,
    /// so the inputs that this returns go to the game.
    ///
    /// # Errors
    /// As [`Remaps::remap`].
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the key menu of the game UI (#325) calls it")
    )]
    pub fn remap(
        &mut self,
        action: &str,
        old: &str,
        new: &str,
        mode: Mode,
    ) -> crate::Result<Vec<Input>> {
        self.remaps.remap(action, old, new, mode)?;
        let remaps = &self.remaps;
        let inputs = self.keys.rebind(|action, key| remaps.key(action, key));
        Ok(self.walks(inputs))
    }

    /// Notes where these inputs walk, and gives them back.
    fn walks(&mut self, inputs: Vec<Input>) -> Vec<Input> {
        for input in &inputs {
            if let Input::Move(walk) = input {
                self.walk = *walk;
            }
        }
        inputs
    }
}

impl Controls<Arena> for Follow {
    fn view(&self) -> View {
        let target = self.target + AHEAD;
        View {
            eye: target + TO_EYE * self.distance,
            target,
            angle: 0.8,
            to_sun: Vec3::new(-0.5, 1.0, 0.35),
            shadows: 10.0 + self.distance * 0.5,
            sight: 60.0 + self.distance * 2.0,
        }
    }

    fn follow(&mut self, focus: Vec3, elapsed: Duration) {
        // The same way at any frame rate.
        let left = (-elapsed.as_secs_f32() / LAG).exp();
        self.target = focus.lerp(self.target, left);
    }

    fn reset(&mut self) {
        self.distance = DISTANCE;
    }

    fn zoom(&mut self, steps: f32) {
        self.distance = (self.distance * 0.9_f32.powf(steps)).clamp(NEAREST, FURTHEST);
    }

    fn mouse(&mut self, _: f32, _: f32) {}

    fn key(&mut self, key: &str, down: bool) -> Vec<Input> {
        let inputs = self.keys.set(key, down);
        self.walks(inputs)
    }

    fn uses(&self, key: &str) -> bool {
        self.keys.uses(key)
    }

    fn release(&mut self) -> Vec<Input> {
        let inputs = self.keys.release();
        self.walks(inputs)
    }

    fn held(&self) -> Vec<Input> {
        if self.walk == [0.0; 2] {
            return vec![];
        }
        vec![Input::Move(self.walk)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_arena::DOCUMENTS;

    fn follow() -> Follow {
        Follow::new(&Setup::from_texts(&DOCUMENTS).unwrap())
    }

    #[test]
    fn a_change_in_a_game_lets_go_of_the_old_key() {
        let mut follow = follow();
        assert_eq!(follow.key("Key.D", true), [Input::Move([1.0, 0.0])]);
        let done = follow
            .remap("Move", "Key.D", "Key.L", Mode::Report)
            .unwrap();
        assert_eq!(done, [Input::Move([0.0, 0.0])]);
        assert_eq!(follow.key("Key.L", true), [Input::Move([1.0, 0.0])]);
        assert_eq!(follow.remaps().key("Move", "Key.D"), "Key.L");
    }

    /// Where a point is in the picture: from -1 to 1, to the right and up.
    fn place(view: &View, aspect: f32, p: Vec3) -> [f32; 2] {
        let m = view.matrix(aspect);
        let row = |r: usize| m[0][r] * p.x + m[1][r] * p.y + m[2][r] * p.z + m[3][r];
        [row(0) / row(3), row(1) / row(3)]
    }

    #[test]
    fn forward_is_up_in_the_picture() {
        let view = follow().view();
        let [x, y] = place(&view, 1.6, Vec3::ZERO);
        assert!(
            x.abs() < 1e-3 && (0.0..0.4).contains(&y),
            "the hero: {x} {y}"
        );
        assert!(place(&view, 1.6, -Vec3::Z)[1] > y);
        assert!(place(&view, 1.6, Vec3::X)[0] > x);
        for (a, b) in [(RIGHT, UP), (UP, TO_EYE), (TO_EYE, RIGHT)] {
            assert!(a.dot(b).abs() < 1e-6 && (a.length() - 1.0).abs() < 1e-6);
        }
        assert!((facing().rotate(Vec3::Z) - TO_EYE).length() < 1e-5);
        assert!((facing().rotate(Vec3::Y) - UP).length() < 1e-5);
    }

    #[test]
    fn everybody_is_in_the_first_picture() {
        let view = follow().view();
        for aspect in [1.0, 1.6, 2.4] {
            // Both goblins, and the start of the lava.
            for (x, z) in [(5.0, 3.0), (-4.0, 6.0), (0.0, 6.0)] {
                let [x, y] = place(&view, aspect, Vec3::new(x, 0.0, z));
                assert!(x.abs() < 0.95 && y.abs() < 0.95, "{aspect}: {x} {y}");
            }
        }
    }

    #[test]
    fn the_camera_comes_after_the_hero_at_any_frame_rate() {
        let to = Vec3::new(3.0, 0.0, -2.0);
        let mut ends = vec![];
        for frames in [6_u16, 12, 24] {
            let mut follow = follow();
            let mut left = to.length();
            for _ in 0..frames {
                follow.follow(to, Duration::from_millis(200) / u32::from(frames));
                let now = (follow.target - to).length();
                assert!(now < left, "nearer with each frame");
                left = now;
            }
            ends.push(left);
        }
        assert!(
            ends.iter().all(|end| (end - ends[0]).abs() < 1e-3),
            "{ends:?}"
        );
        assert!(ends[0] > 0.1, "not at once");
        let mut follow = follow();
        follow.follow(to, Duration::MAX);
        assert_eq!(follow.target, to);
    }

    #[test]
    fn the_zoom_has_ends_and_a_way_back() {
        let mut follow = follow();
        let away = |f: &Follow| (f.view().eye - f.view().target).length();
        for (steps, want) in [(1e3, NEAREST), (-1e3, FURTHEST)] {
            follow.zoom(steps);
            assert!((away(&follow) - want).abs() < 1e-3);
        }
        follow.reset();
        assert!((away(&follow) - DISTANCE).abs() < 1e-3);
    }

    #[test]
    fn nobody_walks_on_after_the_window_lost_the_keys() {
        let mut follow = follow();
        assert_eq!(follow.key("Key.D", true), [Input::Move([1.0, 0.0])]);
        assert_eq!(follow.release(), [Input::Move([0.0, 0.0])]);
        assert_eq!(follow.release(), []);
        assert_eq!(follow.key("Key.D", false), []);
        assert_eq!(follow.key("Key.D", true), [Input::Move([1.0, 0.0])]);
    }
}
