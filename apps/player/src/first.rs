//! A first-person camera with mouse look, for any game. The camera sits at the head of what it
//! follows and turns with the mouse on the same frame, before the server or even the next tick has
//! heard of it. A hook turns the look into the game's own input, if the game has one.

use crate::show::Controls;
// The look goes into the game, so it must have the same bits on every platform.
use kepler_math::{Vec3, f32 as math};
use kepler_render::View;
use kepler_replay::Game;
use std::{f32::consts::FRAC_PI_2, time::Duration};

/// Radians per point of mouse movement.
pub const SENSITIVITY: f32 = 0.0025;
/// The eye above the place of what it follows, in metres.
pub const HEAD: f32 = 1.6;
/// Between two edges of the picture. Wider than a camera from above, as people see more of the
/// side when the world is around them.
const ANGLE: f32 = 1.2;
/// Never quite straight up or down, where left and right would have no meaning.
const MOST_PITCH: f32 = FRAC_PI_2 - 0.01;

/// Where the player looks. The game turns its character by `yaw`, and the camera by `pitch` too.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Around the vertical axis, to the right. 0 looks along -Z, as forward is in arena.
    pub yaw: f32,
    /// Up from the horizon.
    pub pitch: f32,
}

impl Look {
    /// The direction of the look, of length one.
    #[must_use]
    pub fn forward(self) -> Vec3 {
        let (sin_yaw, cos_yaw) = math::sin_cos(self.yaw);
        let (sin_pitch, cos_pitch) = math::sin_cos(self.pitch);
        Vec3::new(sin_yaw * cos_pitch, sin_pitch, -cos_yaw * cos_pitch)
    }
}

/// Turns a look into the game's own input. `None` gives the game nothing for this look.
pub type Hook<I> = Box<dyn FnMut(Look) -> Option<I>>;

/// A first-person camera at the head of what it follows. Keys and buttons go to `keys`, the
/// controls of the game, and the mouse looks.
pub struct FirstPerson<G: Game, C> {
    keys: C,
    look: Look,
    head: Vec3,
    sensitivity: f32,
    hook: Option<Hook<G::Input>>,
}

impl<G: Game, C: Controls<G>> FirstPerson<G, C> {
    /// A camera that only looks: the game hears nothing of it.
    pub fn new(keys: C) -> Self {
        Self {
            keys,
            look: Look {
                yaw: 0.0,
                pitch: 0.0,
            },
            head: Vec3::Y * HEAD,
            sensitivity: SENSITIVITY,
            hook: None,
        }
    }

    /// Gives the game the input that `hook` makes of each look.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the shooter of #896 hooks its look")
    )]
    pub fn with_hook(mut self, hook: impl FnMut(Look) -> Option<G::Input> + 'static) -> Self {
        self.hook = Some(Box::new(hook));
        self
    }

    /// Radians per point, such as the player's setting. Negative turns the other way.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "a setting of the shooter of #896")
    )]
    pub fn set_sensitivity(&mut self, sensitivity: f32) {
        self.sensitivity = sensitivity;
    }

    /// Where the player looks now.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the shooter of #896 aims with it")
    )]
    pub fn look_now(&self) -> Look {
        self.look
    }

    fn turn(&mut self, x: f32, y: f32) {
        let yaw = self.look.yaw + x * self.sensitivity;
        // Keep it small, so that it keeps its precision after many turns.
        let yaw = math::rem(yaw, std::f32::consts::TAU);
        // The mouse down looks down.
        let pitch = self.look.pitch - y * self.sensitivity;
        self.look = Look {
            yaw,
            pitch: math::clamp(pitch, -MOST_PITCH, MOST_PITCH),
        };
    }
}

impl<G: Game, C: Controls<G>> Controls<G> for FirstPerson<G, C> {
    fn view(&self) -> View {
        let keys = self.keys.view();
        View {
            eye: self.head,
            target: self.head + self.look.forward(),
            angle: ANGLE,
            to_sun: keys.to_sun,
            shadows: keys.shadows,
            sight: keys.sight,
        }
    }

    /// At once: a head that lags behind would make people sick.
    fn follow(&mut self, focus: Vec3, elapsed: Duration) {
        self.keys.follow(focus, elapsed);
        self.head = focus + Vec3::Y * HEAD;
    }

    fn reset(&mut self) {
        self.keys.reset();
        self.look = Look {
            yaw: 0.0,
            pitch: 0.0,
        };
    }

    /// There is no distance to change.
    fn zoom(&mut self, _: f32) {}

    /// A free pointer doesn't look: it may be on its way to another window.
    fn mouse(&mut self, _: f32, _: f32) {}

    fn look(&mut self, x: f32, y: f32) -> Vec<G::Input> {
        self.turn(x, y);
        let look = self.look;
        self.hook
            .as_mut()
            .and_then(|hook| hook(look))
            .into_iter()
            .collect()
    }

    fn is_looking(&self) -> bool {
        true
    }

    fn key(&mut self, key: &str, down: bool) -> Vec<G::Input> {
        self.keys.key(key, down)
    }

    fn uses(&self, key: &str) -> bool {
        self.keys.uses(key)
    }

    fn release(&mut self) -> Vec<G::Input> {
        self.keys.release()
    }

    fn held(&self) -> Vec<G::Input> {
        self.keys.held()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        orbit::Orbit,
        player::Player,
        scene::{Pile, Scene, Throw},
    };

    /// A small game with mouse look: a ball flies where the player looks.
    fn first_person() -> FirstPerson<Scene, Orbit> {
        FirstPerson::new(Orbit::new(0)).with_hook(|look| {
            Some(Throw {
                from: Vec3::new(0.0, 5.0, 0.0),
                velocity: look.forward() * 20.0,
            })
        })
    }

    fn direction(view: &View) -> Vec3 {
        (view.target - view.eye).normalized().unwrap()
    }

    #[test]
    fn the_camera_follows_a_mouse_delta_on_the_same_frame() {
        let mut controls = first_person();
        controls.follow(Vec3::new(3.0, 0.0, 4.0), Duration::ZERO);
        let before = controls.view();
        assert_eq!(before.eye, Vec3::new(3.0, HEAD, 4.0));
        assert!((direction(&before) - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-6);

        // A quarter turn to the right, and nothing else happens before the next view.
        let quarter = FRAC_PI_2 / SENSITIVITY;
        controls.look(quarter, 0.0);
        let after = controls.view();
        assert_eq!(after.eye, before.eye);
        assert!((direction(&after) - Vec3::X).length() < 1e-4, "{after:?}");

        // The mouse down looks down.
        controls.look(0.0, quarter / 2.0);
        let down = direction(&controls.view());
        assert!(down.y < -0.7 && down.x > 0.7, "{down:?}");
    }

    #[test]
    fn the_head_goes_with_what_it_follows_at_once() {
        let mut controls = first_person();
        controls.follow(Vec3::new(-2.0, 1.0, 7.0), Duration::from_millis(1));
        assert_eq!(controls.view().eye, Vec3::new(-2.0, 1.0 + HEAD, 7.0));
    }

    #[test]
    fn the_look_never_goes_over_the_top() {
        let mut controls = first_person();
        for y in [-1e9, 1e9] {
            controls.look(0.0, y);
            let way = direction(&controls.view());
            assert!(way.y.abs() < 1.0, "{way:?}");
            assert!(way.cross(Vec3::Y).length() > 1e-3, "{way:?}");
        }
    }

    #[test]
    fn the_sensitivity_scales_the_turn_and_reset_looks_ahead() {
        let mut controls = first_person();
        controls.set_sensitivity(-2.0 * SENSITIVITY);
        controls.look(100.0, 0.0);
        let look = controls.look_now();
        assert!(
            (look.yaw - math::rem(-0.5, std::f32::consts::TAU)).abs() < 1e-5,
            "{look:?}"
        );
        controls.reset();
        assert_eq!(
            controls.look_now(),
            Look {
                yaw: 0.0,
                pitch: 0.0
            }
        );
    }

    #[test]
    fn the_hook_gives_the_game_a_look_input_for_its_tick() {
        let mut controls = first_person();
        let mut player = Player::new(Pile { bodies: 0 });
        // Only the floor.
        assert_eq!(player.picture().things.len(), 1);
        let inputs = controls.look(FRAC_PI_2 / SENSITIVITY, 0.0);
        assert_eq!(inputs.len(), 1);
        player.input(inputs);
        player.step().unwrap();
        let ball = player.picture().things[1].at.position;
        // It flew to the right, where the player looks now.
        assert!(ball.x > 0.1 && ball.z.abs() < 1e-3, "{ball:?}");
    }

    /// Or its body and its bars would fill the picture of its own eyes.
    #[test]
    fn the_picture_from_inside_leaves_out_what_the_camera_follows() {
        use crate::arena::ArenaShow;
        use kepler_arena::{DOCUMENTS, Setup};
        let setup = std::sync::Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let player = Player::new(ArenaShow::new(setup));
        let (outside, inside) = (player.picture(), player.picture_seen(true));
        assert!(outside.focus.is_some());
        assert_eq!(inside.focus, outside.focus);
        let near = |things: &[kepler_render::Thing]| {
            let focus = outside.focus.unwrap();
            let near = things
                .iter()
                .filter(|t| (t.at.position - focus).length() < 1.0);
            near.count()
        };
        assert!(near(&outside.things) + near(&outside.signs) > 0);
        assert_eq!(near(&inside.things) + near(&inside.signs), 0);
        // The ground stays, though arena keeps it with the hero's entity.
        let ground = |p: &crate::player::Picture| {
            let ground = p.things.iter().filter(|t| t.squares);
            ground.count()
        };
        assert_eq!(ground(&inside), 1);
        assert_eq!(ground(&outside), 1);
        let all = |p: &crate::player::Picture| p.things.len() + p.signs.len() + p.figures.len();
        assert!(all(&inside) > 0, "the others are still there");
        assert!(all(&inside) < all(&outside));
    }

    /// Arena's keys go through the first-person camera as through arena's own, and the wheel,
    /// which zooms arena's camera, does nothing at the eyes.
    #[test]
    fn the_keys_of_the_game_go_through_and_the_wheel_does_nothing() {
        use crate::follow::Follow;
        use kepler_arena::{Arena, DOCUMENTS, Input, Setup};
        let setup = Setup::from_texts(&DOCUMENTS).unwrap();
        let mut follow = Follow::new(&setup);
        let mut first: FirstPerson<Arena, Follow> = FirstPerson::new(Follow::new(&setup));
        assert_eq!(first.key("Key.D", true), follow.key("Key.D", true));
        assert_eq!(first.uses("Key.D"), follow.uses("Key.D"));
        assert_eq!(first.held(), follow.held());
        assert!(!first.held().is_empty());
        assert_eq!(first.release(), [Input::Move([0.0; 2])]);
        assert!(first.held().is_empty());

        let before = first.view();
        first.zoom(5.0);
        assert_eq!(first.view(), before);
        follow.zoom(5.0);
        assert!(first.is_looking() && !follow.is_looking());
    }

    /// A game that says nothing else keeps none of what the camera follows in a picture from its
    /// eyes, and its own controls don't look.
    #[test]
    fn by_default_all_of_what_the_camera_follows_is_its_character() {
        use crate::show::Show;
        let pile = Pile { bodies: 0 };
        let entity = kepler_ecs::World::new().spawn();
        assert!(pile.is_of_character((entity, 0)));
        assert!(pile.is_of_character((entity, u16::MAX)));

        let mut orbit = Orbit::new(0);
        assert!(!Controls::<Scene>::is_looking(&orbit));
        assert!(Controls::<Scene>::look(&mut orbit, 300.0, 0.0).is_empty());
        // As a mouse that moves without a held pointer.
        let mut moved = Orbit::new(0);
        moved.mouse(300.0, 0.0);
        assert_eq!(orbit.view(), moved.view());
    }

    #[test]
    fn without_a_hook_the_game_hears_nothing_of_the_look() {
        let mut controls: FirstPerson<Scene, Orbit> = FirstPerson::new(Orbit::new(0));
        assert!(controls.look(50.0, 20.0).is_empty());
        assert!(controls.is_looking());
        // Keys still go to the game's controls.
        assert_eq!(controls.key("Key.B", true).len(), 1);
        assert!(controls.uses("Key.B"));
        // A free pointer doesn't turn the camera.
        let before = controls.view();
        controls.mouse(300.0, 0.0);
        assert_eq!(controls.view(), before);
    }
}
