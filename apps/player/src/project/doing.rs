//! What an entity of a project does in the picture: the state that its signs, its tags and its
//! attributes pick, how fast its clip plays, where it faces and where its feet stand. Only the
//! picture keeps it, so nothing here can change a state hash.

use crate::figure::{Character, place};
use kepler_anim::{Animator, Doing, Ik, TICKS_PER_SECOND, When};
use kepler_math::{Quat, Transform, Vec3};
use kepler_project::{Faces, Figure};
use kepler_ugas::{AbilityId, AttributeId, TagId, View};
use std::collections::BTreeMap;

/// The sign of an animation state for an entity that moves over the floor faster than
/// [`MOVING_SPEED`]. A fall or a jump on the spot is no walk.
const MOVING_SIGN: &str = "moving";
/// In metres in a second. Slower is resting: a body on the floor never quite stops.
const MOVING_SPEED: f32 = 0.1;

/// What the picture remembers of an entity that a model draws.
pub struct Puppet {
    /// The index of the figure that draws it. Another model has other clips and other feet.
    figure: usize,
    pub animator: Animator,
    /// Where its planted feet are held.
    pub ik: Ik,
    /// Where it last went to, for [`Faces::Way`].
    facing: Quat,
    /// Of each state that tests the entity, what the test saw.
    tests: BTreeMap<Doing, Test>,
}

/// What the test of a state saw until now.
#[derive(Clone, Copy, Default)]
struct Test {
    /// The attribute at the last tick.
    amount: Option<f64>,
    /// The tick it last lost some of the attribute.
    since: Option<u64>,
}

impl Test {
    /// Whether `when` holds at `tick` for the entity that `view` reads. A sign never does.
    fn holds(&mut self, when: &When, view: Option<&View<'_>>, tick: u64) -> bool {
        let Some(view) = view else {
            return false;
        };
        match when {
            When::Sign(_) => false,
            When::Tags(tags) => (tags.iter()).any(|tag| view.all_tag_count(TagId::of(tag)) > 0),
            When::Runs(ability) => {
                let ability = AbilityId::of(ability);
                let mut grants = view.grants().iter().filter(|g| g.ability == ability);
                grants.any(|grant| view.is_active(grant.handle))
            }
            When::Loses { attribute, ticks } => {
                // After a step back in time, what was seen later didn't happen.
                self.since = self.since.filter(|since| *since <= tick);
                let amount = view.current(AttributeId::of(attribute));
                if let (Some(before), Some(now)) = (self.amount, amount)
                    && now < before
                {
                    self.since = Some(tick);
                }
                self.amount = amount;
                self.since.is_some_and(|since| tick - since < *ticks)
            }
        }
    }
}

impl Puppet {
    /// At rest in the model of the figure at the index `figure`, and facing as an entity that is
    /// turned by `turned`.
    pub fn new(figure: usize, character: &Character, turned: Quat, tick: u64) -> Self {
        let ahead = turned.rotate(Vec3::Z);
        Self {
            figure,
            animator: Animator::new(character.clips.states().rest(), tick),
            ik: Ik::default(),
            facing: towards(ahead).unwrap_or(Quat::IDENTITY),
            tests: BTreeMap::new(),
        }
    }

    /// Starts again if another figure draws the entity now, such as after it got a tag. It still
    /// faces where it did.
    pub fn draw_as(&mut self, figure: usize, character: &Character, tick: u64) {
        if self.figure != figure {
            *self = Self::new(figure, character, self.facing, tick);
        }
    }

    /// Goes on to `tick`, where the entity that `view` reads is at `at` and goes at `velocity`, in
    /// metres in a second. Gives how the model is turned.
    pub fn step(
        &mut self,
        character: &Character,
        figure: &Figure,
        view: Option<&View<'_>>,
        at: Transform,
        velocity: Vec3,
        tick: u64,
    ) -> Quat {
        let states = character.clips.states();
        // Each test sees each tick, also while an earlier state wins.
        let held: Vec<Doing> = (states.iter())
            .filter(|&doing| {
                let when = states.condition(doing);
                when.is_some_and(|when| {
                    let test = self.tests.entry(doing).or_default();
                    test.holds(when, view, tick)
                })
            })
            .collect();
        let pick = |is_moving: bool| {
            states.first(|doing, when| match when {
                When::Sign(sign) => is_moving && sign == MOVING_SIGN,
                _ => held.contains(&doing),
            })
        };
        let fallen = character.roles.on_origin;
        let is_down = fallen.is_some() && fallen == Some(pick(false));
        // Up from down it may stand somewhere else at once, which is no step.
        let got_up = !is_down && fallen == Some(self.animator.doing());
        let flat = Vec3::new(velocity.x, 0.0, velocity.z);
        let speed = flat.length();
        let is_moving = speed > MOVING_SPEED && !got_up;
        let mut doing = pick(is_moving);
        if is_moving && !is_down {
            self.facing = towards(flat).unwrap_or(self.facing);
        }
        // The walk or the run, from the speed, plays as fast as the character goes, so that its
        // feet stay put on the floor.
        let mut rate = 1.0;
        if character.roles.walk == Some(doing) {
            doing = character.gait(speed, figure.scale).unwrap_or(doing);
            rate = character.rate(doing, speed, figure.scale);
        }
        let (model, clips) = (&character.model, &character.clips);
        doing = self.animator.after(doing, model, clips, tick);
        self.animator.update_at_rate(doing, tick, rate);

        let rotation = match figure.turns {
            Faces::Body => at.rotation,
            Faces::Way => self.facing,
        };
        let [x, y, z] = figure.offset;
        let stands = Transform {
            position: at.position + rotation.rotate(Vec3::new(x, y, z)),
            rotation,
        };
        let (clip, seconds) = self.animator.time(model, clips, tick, 0.0);
        let stands = place(stands, figure.scale);
        self.ik.update(model, clip, seconds, &stands, &[]);
        rotation
    }
}

/// Upright, with the +Z of a glTF model along `way` over the floor. `None` if that is nowhere.
fn towards(way: Vec3) -> Option<Quat> {
    let is_flat = way.x != 0.0 || way.z != 0.0;
    is_flat.then(|| Quat::from_axis_angle(Vec3::Y, kepler_math::f32::atan2(way.x, way.z)))
}

/// The velocity of an entity that is shown to go `per_tick` metres in a tick.
pub fn shown_velocity(per_tick: Vec3) -> Vec3 {
    per_tick * TICKS_PER_SECOND
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_anim::{States, TEST_FIGURE};
    use kepler_project::Drawn;

    const STATES: &str = r#"
        rest = "stand"
        [[state]]
        name = "slump"
        when = { tags = ["X.Down"] }
        clips = ["death"]
        role = "on-origin"
        [[state]]
        name = "stroll"
        when = "moving"
        clips = ["walk"]
        loops = true
        role = "walk"
        [[state]]
        name = "dash"
        clips = ["cast"]
        loops = true
        role = "run"
        [[state]]
        name = "stand"
        clips = ["idle"]
        loops = true
    "#;

    /// The test model, with a stride, as its box has no feet to measure.
    fn character() -> Character {
        let mut character =
            Character::new(TEST_FIGURE, None, &States::new(STATES).unwrap()).unwrap();
        character.walk_stride = Some(1.0);
        character.run_stride = Some(4.0);
        character
    }

    fn figure(turns: Faces) -> Figure {
        Figure {
            draws: Drawn::Controller("Thing".into()),
            model: "thing.glb".into(),
            markers: None,
            scale: 0.5,
            offset: [0.0; 3],
            turns,
            extra: vec![],
            clips: BTreeMap::new(),
        }
    }

    fn named(character: &Character, name: &str) -> Doing {
        character.clips.states().get(name).unwrap()
    }

    /// Walking slowly and running fast, the clip goes on as fast as the entity does.
    #[test]
    fn a_walk_and_a_run_play_as_fast_as_it_goes() {
        let (character, figure) = (character(), figure(Faces::Way));
        for (speed, name, rate) in [
            (0.5, "stroll", 1.0),
            (0.9, "stroll", 1.8),
            (3.0, "dash", 1.5),
        ] {
            let mut puppet = Puppet::new(0, &character, Quat::IDENTITY, 0);
            let at = Transform::default();
            for tick in 0..=6 {
                puppet.step(&character, &figure, None, at, Vec3::X * speed, tick);
            }
            assert_eq!(puppet.animator.doing(), named(&character, name), "{speed}");
            let (_, seconds) = puppet
                .animator
                .time(&character.model, &character.clips, 6, 0.0);
            assert!((seconds - 0.1 * rate).abs() < 1e-5, "{speed}: {seconds}");
        }
    }

    /// It faces where it goes over the floor, and stays so at rest. Without the switch it is turned
    /// as its body is.
    #[test]
    fn it_faces_its_way_only_when_the_figure_says_so() {
        let character = character();
        let turned = Quat::from_axis_angle(Vec3::X, 1.0);
        let at = Transform {
            rotation: turned,
            ..Transform::default()
        };
        let mut puppet = Puppet::new(0, &character, turned, 0);
        let way = figure(Faces::Way);
        let mut step = |velocity, tick| {
            let rotation = puppet.step(&character, &way, None, at, velocity, tick);
            rotation.rotate(Vec3::Z)
        };
        let near = |a: Vec3, b: Vec3| assert!((a - b).length() < 1e-5, "{a:?} {b:?}");
        // At first it is upright, ahead as its body is.
        near(step(Vec3::ZERO, 1), Vec3::Z);
        near(step(Vec3::new(-2.0, 5.0, 0.0), 2), -Vec3::X);
        near(step(Vec3::ZERO, 3), -Vec3::X);
        // Falling straight down is no way to face.
        near(step(Vec3::Y * -9.0, 4), -Vec3::X);
        let body = puppet.step(&character, &figure(Faces::Body), None, at, Vec3::X, 5);
        assert_eq!(body, turned);
    }

    /// Who falls or jumps on the spot doesn't walk in the air.
    #[test]
    fn straight_up_or_down_is_no_walk() {
        let (character, figure) = (character(), figure(Faces::Way));
        let mut puppet = Puppet::new(0, &character, Quat::IDENTITY, 0);
        let at = Transform::default();
        for (tick, velocity, name) in [
            (1, Vec3::Y * -9.0, "stand"),
            (2, Vec3::new(0.05, 4.0, 0.0), "stand"),
            (3, Vec3::new(0.5, -9.0, 0.0), "stroll"),
        ] {
            puppet.step(&character, &figure, None, at, velocity, tick);
            assert_eq!(puppet.animator.doing(), named(&character, name), "{tick}");
        }
    }

    /// Up from down it may be elsewhere at once: that is no walk and turns nobody.
    #[test]
    fn getting_up_elsewhere_is_no_step() {
        let (character, figure) = (character(), figure(Faces::Way));
        let mut puppet = Puppet::new(0, &character, Quat::IDENTITY, 0);
        puppet.animator = Animator::new(named(&character, "slump"), 0);
        let at = Transform::default();
        let jump = Vec3::X * 500.0;
        let turned = puppet.step(&character, &figure, None, at, jump, 1);
        assert_eq!(puppet.animator.doing(), named(&character, "stand"));
        assert_eq!(turned, Quat::IDENTITY);
        puppet.step(&character, &figure, None, at, Vec3::X, 2);
        assert_eq!(puppet.animator.doing(), named(&character, "dash"));
    }
}
