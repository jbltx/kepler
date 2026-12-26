use kepler_ecs::codec::{Reader, Writer};
use kepler_ecs::{Entity, Error, Part, Schedule, World};
use kepler_math::Vec3;
use kepler_physics::{Body, Ground, Heights, Joint, Motion, Physics, Shape};
use std::collections::BTreeMap;

struct Game(World);

impl Game {
    /// A floor with its top at height zero.
    fn new() -> Self {
        let mut game = Self(World::new());
        game.0.add_part(Physics::NAME, Physics::default());
        let half = Vec3::new(20.0, 1.0, 20.0);
        game.add(Body::new(
            Shape::Box { half },
            Motion::Static,
            Vec3::Y * -1.0,
        ));
        game
    }
    fn physics(&self) -> std::cell::RefMut<'_, Physics> {
        self.0.part_mut(Physics::NAME)
    }
    fn add(&mut self, body: Body) -> Entity {
        let e = self.0.spawn();
        self.physics().add_body(e, body);
        e
    }
    fn ball(&mut self, x: f32, y: f32) -> Entity {
        self.add(Body::new(
            Shape::Sphere { radius: 0.5 },
            Motion::Dynamic,
            Vec3::new(x, y, 0.0),
        ))
    }
    fn run(&mut self, ticks: usize) -> u64 {
        for _ in 0..ticks {
            self.physics().step(&BTreeMap::new());
        }
        self.0.hash().unwrap()
    }
    fn height(&self, e: Entity) -> f32 {
        self.physics().transform(e).unwrap().position.y
    }
}

#[test]
fn a_ball_falls_rests_and_sleeps() {
    let mut g = Game::new();
    let ball = g.ball(0.0, 3.0);
    g.run(20);
    assert!(g.height(ball) < 2.6 && g.physics().velocity(ball).unwrap().y < -2.0);
    g.run(300);
    assert!((g.height(ball) - 0.5).abs() < 0.03);
    assert_eq!(g.physics().is_asleep(ball), Some(true));
}

#[test]
fn a_joint_holds_and_goes_with_its_body() {
    let mut g = Game::new();
    let hook = g.add(Body::new(
        Shape::Sphere { radius: 0.1 },
        Motion::Static,
        Vec3::Y * 5.0,
    ));
    let load = g.ball(0.0, 3.9);
    let joint = Joint {
        a: hook,
        b: load,
        anchor_a: Vec3::ZERO,
        anchor_b: Vec3::Y * 1.1,
        cone: 0.5,
        twist: [-0.2, 0.2],
    };
    let id = g.physics().add_joint(joint.clone());
    g.run(200);
    assert!((g.height(load) - 3.9).abs() < 0.05);

    assert!(g.0.despawn(hook));
    assert!(!g.physics().remove_joint(id), "it went with the body");
    g.run(200);
    assert!(g.height(load) < 0.6);
}

#[test]
fn a_sleeping_body_falls_when_its_support_goes() {
    let mut g = Game::new();
    let block = |y| {
        Body::new(
            Shape::Box {
                half: Vec3::new(0.5, 0.5, 0.5),
            },
            Motion::Dynamic,
            Vec3::Y * y,
        )
    };
    let (low, high, far) = (g.add(block(0.5)), g.add(block(1.5)), g.ball(8.0, 0.5));
    g.run(300);
    assert_eq!(
        [low, high, far].map(|e| g.physics().is_asleep(e)),
        [Some(true); 3]
    );
    g.0.despawn(low);
    assert_eq!(
        [high, far].map(|e| g.physics().is_asleep(e)),
        [Some(false), Some(true)]
    );
    g.run(100);
    assert!(g.height(high) < 0.6);
}

/// The case the safe `oxijolt` crate refuses, and the one that rollback needs.
#[test]
fn a_restore_undoes_created_and_removed_bodies() {
    let mut g = Game::new();
    let balls: Vec<_> = (0u8..6)
        .map(|i| g.ball(f32::from(i) * 0.9, 1.0 + f32::from(i)))
        .collect();
    for pair in balls.windows(2) {
        g.physics().add_joint(Joint {
            a: pair[0],
            b: pair[1],
            anchor_a: Vec3::new(0.45, 0.5, 0.0),
            anchor_b: Vec3::new(-0.45, -0.5, 0.0),
            cone: 0.6,
            twist: [-0.3, 0.5],
        });
    }
    g.run(45);
    let snapshot = g.0.save().unwrap();
    let expected: Vec<u64> = (0..200).map(|_| g.run(1)).collect();

    // Remove from the middle, so that Jolt reorders its joints, and reuse the free slot.
    g.0.despawn(balls[2]);
    g.ball(0.3, 4.0);
    g.run(30);
    g.0.load(&snapshot).unwrap();
    assert_eq!(g.0.save().unwrap(), snapshot);
    assert_eq!((0..200).map(|_| g.run(1)).collect::<Vec<_>>(), expected);

    let mut fresh = Game(World::new());
    fresh.0.add_part(Physics::NAME, Physics::default());
    fresh.0.load(&snapshot).unwrap();
    assert_eq!((0..200).map(|_| fresh.run(1)).collect::<Vec<_>>(), expected);
}

/// Two timelines can give the same slot and entity to different bodies.
#[test]
fn a_restore_replaces_a_body_that_took_the_same_place() {
    let mut g = Game::new();
    let snapshot = g.0.save().unwrap();
    let ball = g.ball(0.0, 3.0);
    let with_ball = g.0.save().unwrap();
    let expected = g.run(100);

    g.0.load(&snapshot).unwrap();
    let block = Body::new(
        Shape::Box {
            half: Vec3::new(1.0, 0.2, 0.3),
        },
        Motion::Dynamic,
        Vec3::Y * 2.0,
    );
    assert_eq!(g.add(block), ball);
    g.run(10);
    g.0.load(&with_ball).unwrap();
    assert_eq!(g.run(100), expected);
}

#[test]
fn a_character_walks_climbs_a_step_and_stops_at_a_wall() {
    let mut g = Game::new();
    let block = |half: f32, x: f32| {
        Body::new(
            Shape::Box {
                half: Vec3::new(1.0, half, 5.0),
            },
            Motion::Static,
            Vec3::new(x, half, 0.0),
        )
    };
    g.add(block(0.15, 4.0));
    g.add(block(2.0, 6.0));
    let hero = g.0.spawn();
    g.physics().add_character(hero, Vec3::Y * 1.0);
    assert_eq!(g.physics().ground(hero), Some(Ground::Air));
    let walk = BTreeMap::from([(hero, [3.0, 0.0])]);
    for _ in 0..240 {
        g.physics().step(&walk);
    }
    let at = g.physics().transform(hero).unwrap().position;
    assert!((at.x - 4.65).abs() < 0.1, "stands at the wall, got {at:?}");
    assert!((at.y - 1.15).abs() < 0.1, "stands on the step, got {at:?}");
    assert_eq!(g.physics().ground(hero), Some(Ground::Firm));
}

/// A character on one block, after a second of rest.
fn hero_on_a_block() -> (Game, Entity, Entity, Body) {
    let mut g = Game::new();
    let half = Vec3::new(1.0, 0.5, 1.0);
    let block = Body::new(Shape::Box { half }, Motion::Static, Vec3::Y * 4.0);
    let support = g.add(block.clone());
    let hero = g.0.spawn();
    g.physics().add_character(hero, Vec3::Y * 5.5);
    g.run(60);
    assert_eq!(g.physics().ground(hero), Some(Ground::Firm));
    (g, hero, support, block)
}

#[test]
fn a_character_falls_in_the_tick_its_support_goes() {
    let (mut g, hero, support, _) = hero_on_a_block();
    let before = g.height(hero);
    g.0.despawn(support);
    let snapshot = g.0.save().unwrap();
    g.run(1);
    let speed = g.physics().velocity(hero).unwrap().y;
    assert!((speed + 9.81 / 60.0).abs() < 1e-4, "got {speed}");
    assert!(g.height(hero) < before - 0.002);
    assert_eq!(g.physics().ground(hero), Some(Ground::Air));

    // A restore between the removal and the step doesn't lose it.
    g.0.load(&snapshot).unwrap();
    let expected: Vec<u64> = (0..120).map(|_| g.run(1)).collect();
    let mut fresh = Game(World::new());
    fresh.0.add_part(Physics::NAME, Physics::default());
    for g in [&mut g, &mut fresh] {
        g.0.load(&snapshot).unwrap();
        assert_eq!((0..120).map(|_| g.run(1)).collect::<Vec<_>>(), expected);
    }
}

#[test]
fn a_character_stays_when_its_support_is_replaced() {
    let (mut g, hero, support, block) = hero_on_a_block();
    let before = g.height(hero);
    g.0.despawn(support);
    g.add(block);
    g.run(1);
    assert_eq!(g.physics().ground(hero), Some(Ground::Firm));
    assert_eq!(g.physics().velocity(hero).unwrap().y, 0.0);
    assert!((g.height(hero) - before).abs() < 1e-4);
}

#[test]
fn a_removed_slope_no_longer_blocks_a_character() {
    let mut g = Game(World::new());
    g.0.add_part(Physics::NAME, Physics::default());
    // Too steep to stand on: 63 degrees, rising along X.
    let heights = (0..64u8).map(|i| f32::from(i % 8) * 2.0).collect();
    let slope = g.add(Body::new(
        Shape::Terrain(Heights::new(8, 1.0, heights).unwrap()),
        Motion::Static,
        Vec3::ZERO,
    ));
    let hero = g.0.spawn();
    g.physics().add_character(hero, Vec3::new(0.0, 9.0, 0.0));
    let walk = BTreeMap::from([(hero, [3.0, 0.0])]);
    while g.physics().ground(hero) != Some(Ground::TooSteep) {
        g.physics().step(&walk);
        assert!(g.height(hero) > 0.0, "missed the slope");
    }
    let x = |g: &Game| g.physics().transform(hero).unwrap().position.x;
    let before = x(&g);
    g.0.despawn(slope);
    g.physics().step(&walk);
    let moved = x(&g) - before;
    assert!((moved - 3.0 / 60.0).abs() < 1e-4, "moved {moved}");
}

#[test]
fn terrain_holds_a_body() {
    let mut g = Game(World::new());
    g.0.add_part(Physics::NAME, Physics::default());
    let heights = Heights::new(8, 2.0, vec![1.5; 64]).unwrap();
    g.add(Body::new(
        Shape::Terrain(heights),
        Motion::Static,
        Vec3::ZERO,
    ));
    let ball = g.ball(3.0, 4.0);
    g.run(300);
    assert!((g.height(ball) - 2.0).abs() < 0.05);
    assert_eq!(Heights::new(7, 1.0, vec![0.0; 49]), None);
    assert_eq!(Heights::new(4, 1.0, vec![f32::NAN; 16]), None);
}

#[test]
fn a_nan_is_found() {
    let mut g = Game::new();
    let mut ball = Body::new(Shape::Sphere { radius: 0.5 }, Motion::Dynamic, Vec3::Y);
    ball.linear.x = f32::NAN;
    g.add(ball);
    assert!(matches!(g.0.hash(), Err(Error::NonFinite { .. })));
}

/// Jolt keeps some of these where the poses don't show them, or not at all.
#[test]
fn a_nan_in_a_description_names_the_system_that_wrote_it() {
    fn add(world: &mut World, motion: Motion, change: fn(&mut Body)) -> Entity {
        let mut body = Body::new(Shape::Sphere { radius: 0.5 }, motion, Vec3::Y);
        change(&mut body);
        let e = world.spawn();
        world.part_mut::<Physics>(Physics::NAME).add_body(e, body);
        e
    }
    let culprits: [fn(&mut World); 5] = [
        |w| _ = add(w, Motion::Dynamic, |b| b.friction = f32::NAN),
        |w| _ = add(w, Motion::Dynamic, |b| b.restitution = f32::INFINITY),
        |w| _ = add(w, Motion::Static, |b| b.linear.x = f32::NAN),
        |w| {
            let [a, b] = [(); 2].map(|()| add(w, Motion::Static, |_| ()));
            w.part_mut::<Physics>(Physics::NAME).add_joint(Joint {
                a,
                b,
                anchor_a: Vec3::X * f32::NAN,
                anchor_b: Vec3::ZERO,
                cone: 0.5,
                twist: [0.0, 0.0],
            });
        },
        |w| w.add_part("other", Physics::new(Vec3::new(0.0, f32::NAN, 0.0))),
    ];
    for (i, culprit) in culprits.into_iter().enumerate() {
        let mut world = World::new();
        world.add_part(Physics::NAME, Physics::default());
        let mut schedule = Schedule::new();
        schedule.add("culprit", culprit).add("later", |_| ());
        match schedule.tick(&mut world) {
            Err(Error::NonFinite { system, .. }) => assert_eq!(system, "culprit", "case {i}"),
            other => panic!("case {i}: {other:?}"),
        }
    }
}

#[test]
#[should_panic(expected = "gravity must be along Y")]
fn gravity_must_be_vertical() {
    let _ = Physics::new(Vec3::new(10.0, 0.0, 0.0));
}

#[test]
fn damaged_bytes_are_an_error() {
    let mut g = Game::new();
    g.ball(0.0, 1.0);
    g.run(3);
    let mut out = Writer::new();
    g.physics().save(&mut out).unwrap();
    let bytes = out.into_bytes();
    for cut in (0..bytes.len()).step_by(7) {
        assert!(
            Physics::default()
                .load(&mut Reader::new(&bytes[..cut]))
                .is_err(),
            "cut at {cut}"
        );
    }
}

#[allow(clippy::disallowed_methods)] // No world is ever used by two threads at once.
mod threads {
    use super::*;

    /// joltc has globals that aren't made for this. A race shows up rarely here, and reliably when Jolt
    /// is built with ThreadSanitizer.
    #[test]
    fn worlds_live_side_by_side_on_threads() {
        let play = || {
            let mut g = Game::new();
            g.ball(0.0, 2.0);
            let hero = g.0.spawn();
            g.physics().add_character(hero, Vec3::new(3.0, 1.0, 0.0));
            g.run(60)
        };
        let expected = play();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..20 {
                        assert_eq!(play(), expected);
                    }
                });
            }
        });
    }

    #[test]
    fn a_world_goes_on_the_same_on_another_thread() {
        let start = || {
            let mut g = Game::new();
            g.ball(0.0, 2.0);
            let hero = g.0.spawn();
            g.physics().add_character(hero, Vec3::new(3.0, 1.0, 0.0));
            g.run(20);
            g
        };
        let expected = start().run(60);
        let mut moved = start();
        let there = std::thread::spawn(move || moved.run(60));
        assert_eq!(there.join().unwrap(), expected);
    }
}
