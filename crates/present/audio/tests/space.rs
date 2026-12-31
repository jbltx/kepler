//! Where a sound is heard from, without a device.

use kepler_audio::space::{Curve, Listener, Scene, Space};
use std::collections::BTreeMap;

const NEAR: f32 = 2.0;
const FAR: f32 = 40.0;

#[test]
fn an_inverse_curve_halves_the_level_each_time_the_distance_doubles() {
    let curve = Curve::Inverse {
        near: NEAR,
        far: FAR,
    };
    assert_eq!(curve.gain(0.0), 1.0);
    assert_eq!(curve.gain(NEAR), 1.0);
    assert_eq!(curve.gain(4.0), 0.5);
    assert_eq!(curve.gain(8.0), 0.25);
    assert_eq!(curve.gain(FAR), NEAR / FAR);
    assert_eq!(curve.gain(1_000.0), NEAR / FAR, "no lower after far");
}

#[test]
fn a_linear_curve_falls_in_a_straight_line_to_silence() {
    let curve = Curve::Linear {
        near: NEAR,
        far: FAR,
    };
    assert_eq!(curve.gain(1.0), 1.0);
    assert_eq!(curve.gain(NEAR), 1.0);
    assert_eq!(curve.gain(21.0), 0.5);
    assert_eq!(curve.gain(FAR), 0.0);
    assert_eq!(curve.gain(50.0), 0.0);
}

#[test]
fn the_right_of_a_listener_is_the_right_of_the_picture() {
    // Looking along -z, as a camera behind the hero: the right is +x.
    let ahead = Listener::looking([0.0, 5.0, 5.0], [0.0, 0.0, 0.0]);
    assert_eq!(ahead.right, [1.0, 0.0, 0.0]);
    // Looking along +x: the right is +z.
    let east = Listener::looking([0.0, 0.0, 0.0], [3.0, 0.0, 0.0]);
    assert_eq!(east.right, [0.0, 0.0, 1.0]);
    // Straight down, any way is right: x.
    let down = Listener::looking([0.0, 9.0, 0.0], [0.0, 0.0, 0.0]);
    assert_eq!(down.right, [1.0, 0.0, 0.0]);
}

#[test]
fn a_sound_at_the_side_is_all_on_that_side_and_ahead_in_the_middle() {
    let space = Space::default();
    let listener = Listener::looking([0.0; 3], [0.0, 0.0, -1.0]);
    let still = [0.0; 3];
    let pan = |at| space.hear(&listener, still, at, still).pan;
    assert_eq!(pan([5.0, 0.0, 0.0]), 1.0);
    assert_eq!(pan([-5.0, 0.0, 0.0]), -1.0);
    assert_eq!(pan([0.0, 0.0, -5.0]), 0.0);
    // Behind sounds as in front, until HRTF.
    assert_eq!(pan([3.0, 0.0, 4.0]), pan([3.0, 0.0, -4.0]));
    assert_eq!(pan([3.0, 0.0, 4.0]), 0.6);
    // On the listener: in the middle, at full level, at its pitch.
    let on = space.hear(&listener, [9.0, 0.0, 0.0], [0.0; 3], [0.0; 3]);
    assert_eq!((on.gain, on.pan, on.pitch), (1.0, 0.0, 1.0));
}

#[test]
fn doppler_follows_who_comes_closer_and_stays_within_an_octave() {
    let space = Space {
        speed_of_sound: 100.0,
        ..Space::default()
    };
    let listener = Listener::looking([0.0; 3], [0.0, 0.0, -1.0]);
    let at = [0.0, 0.0, -10.0];
    let pitch = |moving, velocity| space.hear(&listener, moving, at, velocity).pitch;
    let still = [0.0; 3];
    assert_eq!(pitch(still, still), 1.0);
    // The sound comes at 20: 100 / 80.
    assert_eq!(pitch(still, [0.0, 0.0, 20.0]), 1.25);
    // The listener goes towards it at 20: 120 / 100.
    assert_eq!(pitch([0.0, 0.0, -20.0], still), 1.2);
    // Across the line between them changes nothing.
    assert_eq!(pitch([7.0, 0.0, 0.0], [0.0, 3.0, 0.0]), 1.0);
    // As fast as sound, or faster: half the speed of sound at most each, so within an octave.
    assert_eq!(pitch(still, [0.0, 0.0, 1e9]), 2.0);
    assert_eq!(pitch([0.0, 0.0, 1e9], [0.0, 0.0, -1e9]), 0.5);
    // Without Doppler, none.
    let none = Space {
        doppler: 0.0,
        ..space
    };
    assert_eq!(none.hear(&listener, still, at, [0.0, 0.0, 20.0]).pitch, 1.0);
}

#[test]
fn a_place_that_is_not_finite_is_silent_and_not_nan() {
    let space = Space::default();
    let listener = Listener::looking([0.0; 3], [0.0, 0.0, -1.0]);
    let heard = space.hear(&listener, [0.0; 3], [f32::NAN, 0.0, 0.0], [0.0; 3]);
    assert_eq!((heard.gain, heard.pan, heard.pitch), (0.0, 0.0, 1.0));
    let far = space.hear(&listener, [0.0; 3], [f32::INFINITY, 0.0, 0.0], [0.0; 3]);
    assert_eq!(far.gain, 0.0);
}

#[test]
fn a_place_after_no_time_has_no_velocity_left_over() {
    let listener = Listener::looking([0.0; 3], [0.0, 0.0, -1.0]);
    let mut scene = Scene::new(Space::default());
    let at = |z| BTreeMap::from([(1, [0.0, 0.0, z])]);
    scene.place(listener, &at(-20.0), 0.0);
    // 10 units a second towards the listener.
    scene.place(listener, &at(-10.0), 1.0);
    assert!(scene.hear(1).unwrap().pitch > 1.0);
    // Put somewhere else at once, as after a restart: it doesn't move, so no Doppler.
    scene.place(listener, &at(-30.0), 0.0);
    assert_eq!(scene.hear(1).unwrap().pitch, 1.0);
    // The same for the listener.
    let ahead = Listener::looking([0.0, 0.0, -5.0], [0.0, 0.0, -6.0]);
    scene.place(ahead, &at(-30.0), 1.0);
    assert!(scene.hear(1).unwrap().pitch > 1.0);
    scene.place(ahead, &at(-30.0), 0.0);
    assert_eq!(scene.hear(1).unwrap().pitch, 1.0);
}
