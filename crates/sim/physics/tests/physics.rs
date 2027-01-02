use kepler_ecs::codec::{Reader, Writer};
use kepler_ecs::{Entity, Error, Part, Schedule, World};
use kepler_math::{Transform, Vec3};
use kepler_physics::{Body, Ground, Heights, Joint, Motion, Physics, SetError, Shape};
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

#[test]
fn a_removed_joint_no_longer_holds() {
    let mut g = Game::new();
    let hook = g.add(Body::new(
        Shape::Sphere { radius: 0.1 },
        Motion::Static,
        Vec3::Y * 5.0,
    ));
    let load = g.ball(0.0, 3.9);
    let id = g.physics().add_joint(Joint {
        anchor_b: Vec3::Y * 1.1,
        ..joint(hook, load)
    });
    g.run(100);
    assert!((g.height(load) - 3.9).abs() < 0.05);
    assert!(g.physics().remove_joint(id));
    assert!(!g.physics().remove_joint(id), "it is gone already");
    g.run(100);
    assert!(g.height(load) < 0.6);
}

/// Whichever end of a joint the body is, and no other joint.
#[test]
fn a_body_takes_only_its_own_joints_with_it() {
    let mut g = Game::new();
    let [a, b, c, d] = [0.0, 2.0, 4.0, 6.0].map(|x| g.ball(x, 0.5));
    let ab = g.physics().add_joint(joint(a, b));
    let cd = g.physics().add_joint(joint(c, d));
    let da = g.physics().add_joint(joint(d, a));
    assert!(g.0.despawn(b));
    assert!(!g.physics().remove_joint(ab), "b was at its end");
    assert!(g.0.despawn(d));
    assert!(!g.physics().remove_joint(cd), "d was at its end");
    assert!(!g.physics().remove_joint(da), "d was at its start");
    g.run(10);
    assert_eq!(g.physics().entities().len(), 3, "the floor, a and c");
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
    let walker = g.0.spawn();
    g.physics().add_character(walker, Vec3::Y * 1.0);
    assert_eq!(g.physics().ground(walker), Some(Ground::Air));
    let walk = BTreeMap::from([(walker, [3.0, 0.0])]);
    for _ in 0..240 {
        g.physics().step(&walk);
    }
    let at = g.physics().transform(walker).unwrap().position;
    assert!((at.x - 4.65).abs() < 0.1, "stands at the wall, got {at:?}");
    assert!((at.y - 1.15).abs() < 0.1, "stands on the step, got {at:?}");
    assert_eq!(g.physics().ground(walker), Some(Ground::Firm));
}

/// A character on one block, after a second of rest.
fn walker_on_a_block() -> (Game, Entity, Entity, Body) {
    let mut g = Game::new();
    let half = Vec3::new(1.0, 0.5, 1.0);
    let block = Body::new(Shape::Box { half }, Motion::Static, Vec3::Y * 4.0);
    let support = g.add(block.clone());
    let walker = g.0.spawn();
    g.physics().add_character(walker, Vec3::Y * 5.5);
    g.run(60);
    assert_eq!(g.physics().ground(walker), Some(Ground::Firm));
    (g, walker, support, block)
}

#[test]
fn a_character_falls_in_the_tick_its_support_goes() {
    let (mut g, walker, support, _) = walker_on_a_block();
    let before = g.height(walker);
    g.0.despawn(support);
    let snapshot = g.0.save().unwrap();
    g.run(1);
    let speed = g.physics().velocity(walker).unwrap().y;
    assert!((speed + 9.81 / 60.0).abs() < 1e-4, "got {speed}");
    assert!(g.height(walker) < before - 0.002);
    assert_eq!(g.physics().ground(walker), Some(Ground::Air));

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
    let (mut g, walker, support, block) = walker_on_a_block();
    let before = g.height(walker);
    g.0.despawn(support);
    g.add(block);
    g.run(1);
    assert_eq!(g.physics().ground(walker), Some(Ground::Firm));
    assert_eq!(g.physics().velocity(walker).unwrap().y, 0.0);
    assert!((g.height(walker) - before).abs() < 1e-4);
}

/// Replaces `old` with `last` after 255 others in the same slot, enough for the 8 bits in Jolt's ids
/// that tell them apart. Then steps, also after a restore into this world and into a new one.
fn replace_often(g: &mut Game, old: Entity, last: Body) {
    g.0.despawn(old);
    for _ in 0..255 {
        let e = g.ball(15.0, 9.0);
        g.0.despawn(e);
    }
    g.add(last);
    let snapshot = g.0.save().unwrap();
    let expected: Vec<u64> = (0..30).map(|_| g.run(1)).collect();
    let mut fresh = Game(World::new());
    fresh.0.add_part(Physics::NAME, Physics::default());
    for g in [&mut *g, &mut fresh] {
        g.0.load(&snapshot).unwrap();
        assert_eq!((0..30).map(|_| g.run(1)).collect::<Vec<_>>(), expected);
    }
    g.0.load(&snapshot).unwrap();
    g.run(1);
}

#[test]
fn a_character_falls_when_its_support_was_replaced_often() {
    let (mut g, walker, support, mut block) = walker_on_a_block();
    block.at.position.x = 15.0;
    replace_often(&mut g, support, block);
    let speed = g.physics().velocity(walker).unwrap().y;
    assert!((speed + 9.81 / 60.0).abs() < 1e-4, "got {speed}");
}

/// Jolt reuses the contacts of two bodies that didn't move, without a look at their shapes.
#[test]
fn a_body_falls_when_its_support_was_replaced_often_by_another_shape() {
    let mut g = Game::new();
    let support = |shape| Body::new(shape, Motion::Static, Vec3::Y * 4.0);
    let half = Vec3::new(1.0, 0.5, 1.0);
    let block = g.add(support(Shape::Box { half }));
    let ball = g.ball(0.9, 5.0);
    g.run(20);
    let before = g.physics().velocity(ball).unwrap().y;
    assert!(before.abs() < 1e-2, "got {before}");
    // Its bounds overlap those of the ball, but the two don't touch.
    replace_often(&mut g, block, support(Shape::Sphere { radius: 0.6 }));
    let speed = g.physics().velocity(ball).unwrap().y;
    assert!(speed < -0.1, "got {speed}");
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
    let walker = g.0.spawn();
    g.physics().add_character(walker, Vec3::new(0.0, 9.0, 0.0));
    let walk = BTreeMap::from([(walker, [3.0, 0.0])]);
    while g.physics().ground(walker) != Some(Ground::TooSteep) {
        g.physics().step(&walk);
        assert!(g.height(walker) > 0.0, "missed the slope");
    }
    let x = |g: &Game| g.physics().transform(walker).unwrap().position.x;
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

/// Runs `culprit` as a system, and expects an error with its name.
fn assert_named(case: &str, culprit: fn(&mut World)) {
    let mut world = World::new();
    world.add_part(Physics::NAME, Physics::default());
    let good = world.save().unwrap();
    let mut schedule = Schedule::new();
    schedule.add("culprit", culprit).add("later", |_| ());
    match schedule.tick(&mut world) {
        Err(Error::NonFinite { system, .. }) => assert_eq!(system, "culprit", "{case}"),
        other => panic!("{case}: {other:?}"),
    }
    assert!(world.save().is_err(), "{case}: can't be saved");
    match world.load(&good) {
        // The culprit added a part.
        Err(Error::OtherParts { .. }) => (),
        loaded => {
            loaded.unwrap();
            assert_eq!(world.save().unwrap(), good, "{case}: a load repairs it");
        }
    }
}

fn physics(world: &World) -> std::cell::RefMut<'_, Physics> {
    world.part_mut(Physics::NAME)
}

fn add_changed(world: &mut World, change: impl FnOnce(&mut Body)) -> Entity {
    let mut body = Body::new(Shape::Sphere { radius: 0.5 }, Motion::Dynamic, Vec3::Y);
    change(&mut body);
    let e = world.spawn();
    physics(world).add_body(e, body);
    e
}

const BAD: [f32; 3] = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];

#[test]
fn a_non_finite_body_names_the_system_that_wrote_it() {
    type Change = fn(&mut Body, f32);
    let changes: [(&str, Change); 11] = [
        ("box", |b, bad| {
            let half = Vec3::new(1.0, bad, 1.0);
            b.shape = Shape::Box { half };
        }),
        ("sphere", |b, bad| b.shape = Shape::Sphere { radius: bad }),
        ("capsule", |b, bad| {
            b.shape = Shape::Capsule {
                half: bad,
                radius: 0.5,
            };
        }),
        ("capsule radius", |b, bad| {
            b.shape = Shape::Capsule {
                half: 0.5,
                radius: bad,
            };
        }),
        ("position", |b, bad| b.at.position.x = bad),
        ("rotation", |b, bad| b.at.rotation.w = bad),
        ("linear", |b, bad| b.linear.y = bad),
        ("angular", |b, bad| b.angular.z = bad),
        ("friction", |b, bad| b.friction = bad),
        ("restitution", |b, bad| b.restitution = bad),
        ("static", |b, bad| {
            b.motion = Motion::Static;
            b.linear.x = bad;
        }),
    ];
    for (name, change) in changes {
        for bad in BAD {
            let mut world = World::new();
            world.add_part(Physics::NAME, Physics::default());
            let e = add_changed(&mut world, |b| change(b, bad));
            // The same system may go on with the body.
            physics(&world).step(&BTreeMap::new());
            assert!(physics(&world).transform(e).is_some());
            assert!(
                matches!(world.save(), Err(Error::NonFinite { .. })),
                "{name}: {bad}"
            );
        }
    }
    assert_named("radius", |w| {
        add_changed(w, |b| b.shape = Shape::Sphere { radius: f32::NAN });
    });
    assert_named("removed again", |w| {
        let e = add_changed(w, |b| b.at.rotation.x = f32::INFINITY);
        w.despawn(e);
    });
    assert_named("used by a joint", |w| {
        let a = add_changed(w, |b| b.shape = Shape::Sphere { radius: f32::NAN });
        let b = add_changed(w, |_| ());
        physics(w).add_joint(joint(a, b));
        physics(w).step(&BTreeMap::new());
    });
}

fn joint(a: Entity, b: Entity) -> Joint {
    Joint {
        a,
        b,
        anchor_a: Vec3::ZERO,
        anchor_b: Vec3::ZERO,
        cone: 0.5,
        twist: [-0.1, 0.1],
    }
}

#[test]
fn a_non_finite_joint_names_the_system_that_wrote_it() {
    fn add(world: &mut World, change: fn(&mut Joint, f32)) {
        for bad in BAD {
            let [a, b] = [(); 2].map(|()| add_changed(world, |_| ()));
            let mut joint = joint(a, b);
            change(&mut joint, bad);
            physics(world).add_joint(joint);
        }
    }
    assert_named("anchor a", |w| add(w, |j, bad| j.anchor_a.x = bad));
    assert_named("anchor b", |w| add(w, |j, bad| j.anchor_b.y = bad));
    assert_named("cone", |w| add(w, |j, bad| j.cone = bad));
    assert_named("low", |w| add(w, |j, bad| j.twist[0] = bad));
    assert_named("high", |w| add(w, |j, bad| j.twist[1] = bad));
}

#[test]
fn a_non_finite_character_or_walk_names_the_system_that_wrote_it() {
    fn walk(world: &mut World, bad: [f32; 2]) {
        let e = world.spawn();
        physics(world).add_character(e, Vec3::Y);
        physics(world).step(&BTreeMap::from([(e, bad)]));
        assert_eq!(physics(world).transform(e).unwrap().position, Vec3::Y);
        // A good input doesn't hide it.
        physics(world).step(&BTreeMap::new());
    }
    assert_named("position", |w| {
        let e = w.spawn();
        physics(w).add_character(e, Vec3::X * f32::NAN);
    });
    assert_named("walk x", |w| walk(w, [f32::NAN, 0.0]));
    assert_named("walk z", |w| walk(w, [0.0, f32::INFINITY]));
}

#[test]
fn non_finite_gravity_names_the_system_that_wrote_it() {
    let along = |axis: Vec3| BAD.map(|bad| Physics::new(axis * bad));
    for physics in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().flat_map(along) {
        assert!(physics.check_finite().is_err());
    }
    assert_named("gravity", |w| {
        w.add_part("other", Physics::new(Vec3::new(f32::NAN, 0.0, 0.0)));
    });
}

/// Finite values that make no sense are a mistake in the code of the caller.
#[test]
fn a_refused_call_changes_nothing() {
    let mut g = Game::new();
    let (a, b) = (g.ball(0.0, 1.0), g.ball(2.0, 1.0));
    let free = g.0.spawn();
    let before = g.0.save().unwrap();
    let ball = Body::new(Shape::Sphere { radius: 0.5 }, Motion::Dynamic, Vec3::Y);
    let flat = Shape::Sphere { radius: 0.0 };
    let calls: [&dyn Fn(&mut Physics); 6] = [
        &|p| {
            let shape = flat.clone();
            p.add_body(
                free,
                Body {
                    shape,
                    ..ball.clone()
                },
            );
        },
        &|p| p.add_body(a, ball.clone()),
        &|p| p.add_character(a, Vec3::ZERO),
        &|p| _ = p.add_joint(joint(a, a)),
        &|p| _ = p.add_joint(joint(a, free)),
        &|p| {
            let cone = 4.0;
            p.add_joint(Joint {
                cone,
                ..joint(a, b)
            });
        },
    ];
    for (i, call) in calls.into_iter().enumerate() {
        let call = std::panic::AssertUnwindSafe(|| call(&mut g.physics()));
        assert!(std::panic::catch_unwind(call).is_err(), "call {i}");
        assert_eq!(g.0.save().unwrap(), before, "call {i}");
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
            let walker = g.0.spawn();
            g.physics().add_character(walker, Vec3::new(3.0, 1.0, 0.0));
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
            let walker = g.0.spawn();
            g.physics().add_character(walker, Vec3::new(3.0, 1.0, 0.0));
            g.run(20);
            g
        };
        let expected = start().run(60);
        let mut moved = start();
        let there = std::thread::spawn(move || moved.run(60));
        assert_eq!(there.join().unwrap(), expected);
    }
}

fn cube(motion: Motion, at: Vec3) -> Body {
    let half = Vec3::new(0.5, 0.5, 0.5);
    Body::new(Shape::Box { half }, motion, at)
}

#[test]
fn a_set_pose_moves_a_body_keeps_its_velocity_and_survives_a_restore() {
    let mut g = Game::new();
    let ball = g.ball(0.0, 3.0);
    g.run(10);
    let falling = g.physics().velocity(ball).unwrap();
    let turned = kepler_math::Quat {
        x: 0.0,
        y: 0.6,
        z: 0.0,
        w: 0.8,
    };
    let at = Transform {
        position: Vec3::new(5.0, 7.0, -2.0),
        rotation: turned,
    };
    assert_eq!(g.physics().set_transform(ball, at), Ok(()));
    assert_eq!(g.physics().transform(ball), Some(at));
    assert_eq!(g.physics().velocity(ball), Some(falling));
    let snapshot = g.0.save().unwrap();
    let expected: Vec<u64> = (0..60).map(|_| g.run(1)).collect();
    assert!(g.height(ball) < 7.0, "it falls on from there");
    g.0.load(&snapshot).unwrap();
    assert_eq!((0..60).map(|_| g.run(1)).collect::<Vec<_>>(), expected);
}

#[test]
fn a_set_velocity_wakes_a_body() {
    let mut g = Game::new();
    let ball = g.ball(0.0, 0.5);
    g.run(300);
    assert_eq!(g.physics().is_asleep(ball), Some(true));
    let fast = Vec3::new(3.0, 4.0, 0.0);
    assert_eq!(g.physics().set_velocity(ball, fast), Ok(()));
    assert_eq!(g.physics().velocity(ball), Some(fast));
    assert_eq!(g.physics().is_asleep(ball), Some(false));
    g.run(10);
    let x = g.physics().transform(ball).unwrap().position.x;
    assert!(x > 0.4, "it moved to {x}");
}

/// Jolt would cut a faster one to 500 m/s without a word.
#[test]
fn a_set_velocity_is_kept_whole_or_refused() {
    let mut g = Game::new();
    let ball = g.ball(0.0, 0.5);
    let fastest = Vec3::new(300.0, 400.0, 0.0);
    assert_eq!(g.physics().set_velocity(ball, fastest), Ok(()));
    assert_eq!(g.physics().velocity(ball), Some(fastest));
    let faster = Vec3::new(1000.0, 0.0, 0.0);
    assert_eq!(
        g.physics().set_velocity(ball, faster),
        Err(SetError::Invalid("a body is too fast"))
    );
    assert_eq!(g.physics().velocity(ball), Some(fastest));
}

/// A body put back somewhere can start still: its spin goes, and its linear velocity stays. Then
/// it rolls no more on the floor.
#[test]
fn a_set_angular_velocity_stops_a_spin_and_keeps_the_rest() {
    let mut g = Game::new();
    let ball = g.ball(0.0, 0.5);
    g.run(300);
    assert_eq!(g.physics().is_asleep(ball), Some(true));
    // At the limit itself, it is kept whole.
    let spin = Vec3::new(0.0, 0.0, -47.0);
    assert_eq!(g.physics().set_angular_velocity(ball, spin), Ok(()));
    assert_eq!(g.physics().angular_velocity(ball), Some(spin));
    assert_eq!(g.physics().is_asleep(ball), Some(false));
    g.run(30);
    let rolled = g.physics().transform(ball).unwrap().position.x;
    assert!(
        rolled > 0.5,
        "the spin rolls it along the floor to {rolled}"
    );
    let linear = Vec3::new(0.0, 2.0, 0.0);
    g.physics().set_velocity(ball, linear).unwrap();
    assert_eq!(g.physics().set_angular_velocity(ball, Vec3::ZERO), Ok(()));
    assert_eq!(g.physics().angular_velocity(ball), Some(Vec3::ZERO));
    assert_eq!(g.physics().velocity(ball), Some(linear));
    let nobody = g.0.spawn();
    assert_eq!(g.physics().angular_velocity(nobody), None);
}

#[test]
fn what_rested_on_a_moved_body_falls() {
    let mut g = Game::new();
    let (low, high) = (
        g.add(cube(Motion::Dynamic, Vec3::Y * 0.5)),
        g.add(cube(Motion::Dynamic, Vec3::Y * 1.5)),
    );
    g.run(300);
    assert_eq!(g.physics().is_asleep(high), Some(true));
    let away = Transform {
        position: Vec3::new(10.0, 0.5, 0.0),
        rotation: kepler_math::Quat::IDENTITY,
    };
    g.physics().set_transform(low, away).unwrap();
    assert_eq!(
        [low, high].map(|e| g.physics().is_asleep(e)),
        [Some(false); 2]
    );
    g.run(100);
    assert!(g.height(high) < 0.6);
}

#[test]
fn a_static_body_moves_but_stays_asleep() {
    let mut g = Game::new();
    let wall = g.add(cube(Motion::Static, Vec3::new(3.0, 0.5, 0.0)));
    let at = Transform {
        position: Vec3::new(-3.0, 0.5, 0.0),
        rotation: kepler_math::Quat::IDENTITY,
    };
    assert_eq!(g.physics().set_transform(wall, at), Ok(()));
    assert_eq!(g.physics().transform(wall), Some(at));
    assert_eq!(g.physics().is_asleep(wall), Some(true));
    // A snapshot checks that a static body never wakes.
    let snapshot = g.0.save().unwrap();
    g.0.load(&snapshot).unwrap();
}

#[test]
fn a_static_body_moved_onto_a_sleeping_one_wakes_it() {
    let mut g = Game::new();
    let wall = g.add(cube(Motion::Static, Vec3::new(-10.0, 0.5, 0.0)));
    let ball = g.ball(10.0, 0.5);
    g.run(300);
    assert_eq!(g.physics().is_asleep(ball), Some(true));
    let onto = Transform {
        position: Vec3::new(10.3, 0.5, 0.0),
        rotation: kepler_math::Quat::IDENTITY,
    };
    g.physics().set_transform(wall, onto).unwrap();
    assert_eq!(g.physics().is_asleep(ball), Some(false));
    g.run(60);
    let x = g.physics().transform(ball).unwrap().position.x;
    assert!(x < 9.4, "it was pushed out, to {x}");
}

#[test]
fn a_refused_set_changes_nothing() {
    let mut g = Game::new();
    let ball = g.ball(0.0, 3.0);
    let floor = g.physics().entities()[0];
    let walker = g.0.spawn();
    g.physics().add_character(walker, Vec3::new(5.0, 0.0, 0.0));
    let nobody = g.0.spawn();
    let before = g.0.save().unwrap();
    let here = |position| Transform {
        position,
        rotation: kepler_math::Quat::IDENTITY,
    };
    let bent = Transform {
        position: Vec3::ZERO,
        rotation: kepler_math::Quat {
            x: 0.5,
            y: 0.0,
            z: 0.0,
            w: 0.5,
        },
    };
    let mut p = g.physics();
    assert_eq!(
        p.set_transform(nobody, here(Vec3::ZERO)),
        Err(SetError::NoBody)
    );
    assert_eq!(
        p.set_transform(walker, here(Vec3::ZERO)),
        Err(SetError::NoBody)
    );
    assert_eq!(p.set_velocity(nobody, Vec3::ZERO), Err(SetError::NoBody));
    assert_eq!(
        p.set_transform(ball, here(Vec3::X * f32::NAN)),
        Err(SetError::NonFinite)
    );
    assert!(matches!(
        p.set_transform(ball, bent),
        Err(SetError::Invalid(_))
    ));
    assert!(matches!(
        p.set_transform(ball, here(Vec3::X * 100_001.0)),
        Err(SetError::Invalid(_))
    ));
    assert_eq!(
        p.set_velocity(ball, Vec3::Y * f32::INFINITY),
        Err(SetError::NonFinite)
    );
    assert!(matches!(
        p.set_velocity(ball, Vec3::Y * 10_001.0),
        Err(SetError::Invalid(_))
    ));
    assert!(matches!(
        p.set_velocity(floor, Vec3::Y),
        Err(SetError::Invalid(_))
    ));
    assert_eq!(
        p.set_angular_velocity(nobody, Vec3::ZERO),
        Err(SetError::NoBody)
    );
    assert_eq!(
        p.set_angular_velocity(walker, Vec3::ZERO),
        Err(SetError::NoBody)
    );
    assert_eq!(p.angular_velocity(walker), None);
    assert_eq!(
        p.set_angular_velocity(ball, Vec3::Y * f32::NAN),
        Err(SetError::NonFinite)
    );
    assert_eq!(
        p.set_angular_velocity(ball, Vec3::new(30.0, 40.0, 0.1)),
        Err(SetError::Invalid("a body spins too fast"))
    );
    assert_eq!(
        p.set_angular_velocity(floor, Vec3::Y),
        Err(SetError::Invalid("a static body doesn't move"))
    );
    drop(p);
    assert_eq!(g.0.save().unwrap(), before);
    assert_eq!(
        SetError::Invalid("why").to_string(),
        "why",
        "the reason is the message"
    );
}
