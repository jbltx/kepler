//! Plays a scene: runs its ticks in time, and says what to draw in between.

use crate::{
    clock::Clock,
    orbit::Orbit,
    scene::{Look, Scene, Throw},
};
use kepler_ecs::{Entity, Error};
use kepler_math::{Quat, Transform};
use kepler_render::{Shape, Thing};
use std::{collections::BTreeMap, time::Duration};
use web_time::Instant;

pub struct Player {
    bodies: u16,
    scene: Scene,
    clock: Clock,
    /// `None` if the time since then doesn't count.
    last_frame: Option<Instant>,
    paused: bool,
    /// By the tick that applies them. Together with the scene they give the same states again.
    inputs: BTreeMap<u64, Vec<Throw>>,
    /// What there was to see at the last two ticks. The screen is up to one tick behind, because a
    /// position between two known ones is never wrong.
    before: BTreeMap<Entity, Transform>,
    now: Vec<(Entity, Look, Transform)>,
}

impl Player {
    pub fn new(bodies: u16) -> Self {
        let scene = Scene::new(bodies);
        Self {
            bodies,
            clock: Clock::default(),
            last_frame: None,
            paused: false,
            inputs: BTreeMap::new(),
            before: BTreeMap::new(),
            now: scene.looks(),
            scene,
        }
    }

    /// Runs the ticks that are due in a frame at this time. Gives the time since the frame before,
    /// or nothing after a [`rest`](Self::rest).
    pub fn frame(&mut self, now: Instant) -> Result<Option<Duration>, Error> {
        let last = self.last_frame.replace(now);
        let elapsed = last.map(|last| now.saturating_duration_since(last));
        self.advance(elapsed.unwrap_or_default())?;
        Ok(elapsed)
    }

    /// There are no frames for a while. The next one goes on from here, however long it takes.
    pub fn rest(&mut self) {
        self.last_frame = None;
    }

    /// Runs the ticks that are due after this much time.
    fn advance(&mut self, elapsed: Duration) -> Result<(), Error> {
        if self.paused {
            return Ok(());
        }
        for _ in 0..self.clock.advance(elapsed) {
            self.tick()?;
        }
        Ok(())
    }

    fn tick(&mut self) -> Result<(), Error> {
        let inputs = self.inputs.get(&self.scene.ticks()).cloned();
        self.scene.tick(inputs.unwrap_or_default())?;
        self.before = self.now.drain(..).map(|(e, _, at)| (e, at)).collect();
        self.now = self.scene.looks();
        Ok(())
    }

    /// Pauses, and runs one tick.
    pub fn step(&mut self) -> Result<(), Error> {
        self.paused = true;
        self.tick()
    }

    pub fn pause_or_go_on(&mut self) {
        self.paused = !self.paused;
        if !self.paused {
            // A pause shows the last tick. So go on from there, and not from a bit before it.
            self.clock.hurry();
            self.rest();
        }
    }

    /// Goes back to the first tick. A pause stays.
    pub fn restart(&mut self) {
        *self = Self {
            paused: self.paused,
            ..Self::new(self.bodies)
        };
    }

    /// The next tick applies it.
    pub fn throw(&mut self, throw: Throw) {
        let tick = self.scene.ticks();
        self.inputs.entry(tick).or_default().push(throw);
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn ticks(&self) -> u64 {
        self.scene.ticks()
    }

    pub fn hash(&self) -> Result<u64, Error> {
        self.scene.hash()
    }

    /// What to draw now.
    pub fn things(&self) -> Vec<Thing> {
        let part = if self.paused { 1.0 } else { self.clock.part() };
        let thing = |(entity, look, now): &(Entity, Look, Transform)| Thing {
            shape: shape(&look.shape),
            // Something new has no place to come from.
            at: self
                .before
                .get(entity)
                .map_or(*now, |before| blend(*before, *now, part)),
            color: look.color,
            squares: look.squares,
        };
        self.now.iter().map(thing).collect()
    }
}

/// The state after each tick, for comparing two builds. A ball flies at the pile once a second.
pub fn hashes(bodies: u16, ticks: u64) -> Result<Vec<u64>, Error> {
    let throw = Orbit::new(bodies).throw();
    let mut player = Player::new(bodies);
    let hash = |tick| {
        if tick % 60 == 30 {
            player.throw(throw);
        }
        player.step()?;
        player.hash()
    };
    (0..ticks).map(hash).collect()
}

fn shape(shape: &kepler_physics::Shape) -> Shape {
    use kepler_physics::Shape as Solid;
    match *shape {
        Solid::Box { half } => Shape::Box { half },
        Solid::Sphere { radius } => Shape::Sphere { radius },
        Solid::Capsule { half, radius } => Shape::Capsule { half, radius },
        Solid::Terrain(_) => unimplemented!("terrain can't be drawn yet"),
    }
}

/// `part` goes from 0 for `a` to 1 for `b`.
fn blend(a: Transform, b: Transform, part: f32) -> Transform {
    let (p, q) = (a.rotation, b.rotation);
    // Two opposite quaternions are the same rotation. Take the one on the short way.
    let near = p.x * q.x + p.y * q.y + p.z * q.z + p.w * q.w >= 0.0;
    let q_part = if near { part } else { -part };
    let mix = |p: f32, q: f32| p * (1.0 - part) + q * q_part;
    Transform {
        position: a.position.lerp(b.position, part),
        rotation: Quat {
            x: mix(p.x, q.x),
            y: mix(p.y, q.y),
            z: mix(p.z, q.z),
            w: mix(p.w, q.w),
        }
        .normalized(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_math::Vec3;
    use kepler_render::{Canvas, Gpu, Renderer};
    use std::{f32::consts::PI, io::Write};

    const TICKS: u64 = 600;
    const BODIES: u16 = 60;

    fn ball(i: u16) -> Throw {
        Throw {
            from: Vec3::new(f32::from(i) - 5.0, 3.0, 20.0),
            velocity: Vec3::Z * -25.0,
        }
    }

    /// Plays to tick 600 and looks at each frame. The frames take turns with these lengths.
    fn play(
        inputs: &BTreeMap<u64, Vec<Throw>>,
        frames: &[Duration],
        mut look: impl FnMut(&Player),
    ) -> u64 {
        let mut player = Player::new(BODIES);
        player.inputs.clone_from(inputs);
        for frame in frames.iter().cycle() {
            for _ in 0..player.clock.advance(*frame) {
                // The last frame may have more ticks than we want.
                if player.ticks() == TICKS {
                    return player.hash().unwrap();
                }
                player.tick().unwrap();
            }
            look(&player);
        }
        unreachable!("the frames go on forever")
    }

    #[test]
    fn the_frame_rate_does_not_change_the_state() {
        // Somebody plays, and throws a ball in some frames.
        let mut live = Player::new(BODIES);
        for frame in 0_u16.. {
            if frame % 100 == 30 {
                live.throw(ball(frame / 100));
            }
            live.advance(Duration::from_micros(6944)).unwrap();
            live.things();
            if live.ticks() == TICKS {
                break;
            }
        }
        let want = live.hash().unwrap();
        let inputs = live.inputs;
        assert!(inputs.len() > 5);

        let mut alone = Scene::new(BODIES);
        for tick in 0..TICKS {
            let inputs = inputs.get(&tick).cloned().unwrap_or_default();
            alone.tick(inputs).unwrap();
        }
        assert_eq!(alone.hash().unwrap(), want, "without any frames");
        let ms = Duration::from_millis;
        for frames in [
            &[ms(33)][..],
            &[ms(16), ms(17)],
            &[ms(8)],
            &[ms(1), ms(70), ms(500), ms(0)],
        ] {
            let hash = play(&inputs, frames, |player| {
                player.things();
            });
            assert_eq!(hash, want, "{frames:?}");
        }
        // The test would also pass if inputs did nothing.
        assert_ne!(play(&BTreeMap::new(), &[ms(16)], |_| ()), want);

        match pollster::block_on(Gpu::new()) {
            Ok(gpu) => {
                let canvas = Canvas::new(&gpu, [64, 64]);
                let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
                let view = Orbit::new(BODIES).view();
                let hash = play(&inputs, &[ms(33)], |player| {
                    renderer.draw(&gpu, &canvas.frame(), &view, &player.things());
                });
                gpu.wait().unwrap();
                assert_eq!(hash, want, "with a picture for each frame");
            }
            // `eprintln!` would be hidden, because the test passes.
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "SKIPPED the part that draws: {e}");
            }
        }
    }

    #[test]
    fn the_hashes_are_those_of_a_scene_with_a_ball() {
        let hashes = hashes(5, 40).unwrap();
        assert_eq!(hashes.len(), 40);
        let mut alone = Scene::new(5);
        for (tick, hash) in hashes.into_iter().enumerate() {
            alone.tick(vec![]).unwrap();
            // Tick 30 is the first with a ball.
            assert_eq!(hash == alone.hash().unwrap(), tick < 30, "{tick}");
        }
    }

    /// The height of the only ball.
    fn height(player: &Player) -> f32 {
        let things = player.things();
        assert_eq!(things.len(), 2, "the floor and a ball");
        things[1].at.position.y
    }

    #[test]
    fn a_frame_between_two_ticks_is_between_them() {
        let mut player = Player::new(0);
        player.throw(Throw {
            from: Vec3::Y * 50.0,
            velocity: Vec3::Y * -60.0,
        });
        let quarter = Duration::from_nanos(1_000_000_000 / 240 + 1);
        // The first tick makes the ball, so it takes two to have a way.
        for _ in 0..8 {
            player.advance(quarter).unwrap();
        }
        assert_eq!(player.ticks(), 2);
        let mut last = height(&player);
        for _ in 0..12 {
            player.advance(quarter).unwrap();
            let next = height(&player);
            let way = last - next;
            // It falls about 1 m a tick, so a quarter of that a frame.
            assert!((0.24..0.27).contains(&way), "{way}");
            last = next;
        }
    }

    #[test]
    fn a_pause_shows_the_last_tick_and_goes_on_from_there() {
        let mut player = Player::new(0);
        player.throw(Throw {
            from: Vec3::Y * 50.0,
            velocity: Vec3::Y * -60.0,
        });
        let tick = Duration::from_secs(1) / 60;
        player.advance(tick * 4 + tick / 2).unwrap();
        let (ticks, moving) = (player.ticks(), height(&player));
        player.pause_or_go_on();
        let paused = height(&player);
        assert!(paused < moving);
        player.advance(tick * 3).unwrap();
        assert_eq!((player.ticks(), height(&player)), (ticks, paused));
        player.step().unwrap();
        assert_eq!(player.ticks(), ticks + 1);
        let stepped = height(&player);
        assert!(stepped < paused - 0.9);
        player.pause_or_go_on();
        player.advance(Duration::ZERO).unwrap();
        assert!((height(&player) - stepped).abs() < 1e-4, "no step back");
    }

    #[test]
    fn time_without_frames_does_not_count() {
        let mut now = Instant::now();
        let mut player = Player::new(0);
        player.throw(Throw {
            from: Vec3::Y * 90.0,
            velocity: Vec3::Y * -60.0,
        });
        let frame = Duration::from_millis(10);
        for _ in 0..10 {
            now += frame;
            player.frame(now).unwrap();
        }
        // Shorter than a slow frame, longer than one, and a night.
        for long in [40, 300, 30_000_000].map(Duration::from_millis) {
            // Nobody can see the window.
            let (ticks, seen) = (player.ticks(), height(&player));
            player.rest();
            now += long;
            assert_eq!(player.frame(now).unwrap(), None);
            assert_eq!((player.ticks(), height(&player)), (ticks, seen), "{long:?}");
            now += frame;
            assert_eq!(player.frame(now).unwrap(), Some(frame));
            // It falls about 1 m a tick.
            let way = seen - height(&player);
            assert!((0.5..0.8).contains(&way), "{long:?}: {way}");

            // Paused, with a frame at its start and one when the mouse moves.
            player.pause_or_go_on();
            player.frame(now + frame).unwrap();
            player.frame(now + long / 2).unwrap();
            let (ticks, seen) = (player.ticks(), height(&player));
            player.pause_or_go_on();
            now += long;
            assert_eq!(player.frame(now).unwrap(), None);
            assert_eq!(player.ticks(), ticks + 1, "{long:?}");
            assert!((height(&player) - seen).abs() < 1e-4, "{long:?}");
            now += frame;
            player.frame(now).unwrap();
            let way = seen - height(&player);
            assert!((0.5..0.8).contains(&way), "{long:?}: {way}");
        }
        // The system stopped us without a word.
        let (ticks, seen) = (player.ticks(), height(&player));
        now += Duration::from_secs(30);
        player.frame(now).unwrap();
        assert_eq!(player.ticks(), ticks + 1);
        assert!(seen - height(&player) < 1.2);
    }

    #[test]
    fn a_restart_gives_the_first_tick_again() {
        let mut player = Player::new(BODIES);
        let (hash, things) = (player.hash().unwrap(), player.things());
        player.throw(ball(1));
        player.advance(Duration::from_millis(70)).unwrap();
        assert_ne!(player.hash().unwrap(), hash);
        player.restart();
        assert_eq!(player.hash().unwrap(), hash);
        // Nothing slides back from where it was, and the ball isn't thrown again.
        assert_eq!(player.things(), things);
        assert!(player.inputs.is_empty());
    }

    #[test]
    fn a_rotation_takes_the_short_way() {
        let turn = |angle| Transform {
            rotation: Quat::from_axis_angle(Vec3::Y, angle),
            ..Transform::default()
        };
        let mut to = turn(PI - 0.1);
        to.rotation = to.rotation * turn(0.2).rotation;
        let q = to.rotation;
        // The same rotation, written the other way.
        let same = Transform {
            rotation: Quat {
                x: -q.x,
                y: -q.y,
                z: -q.z,
                w: -q.w,
            },
            ..to
        };
        for to in [to, same] {
            let x = blend(turn(PI - 0.1), to, 0.5).rotation.rotate(Vec3::X);
            assert!((x + Vec3::X).length() < 1e-3, "{x:?}");
        }
    }
}
