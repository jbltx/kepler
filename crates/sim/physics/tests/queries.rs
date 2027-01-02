use kepler_ecs::codec::{CodecError, Reader, Writer};
use kepler_ecs::{Entity, Error, Part, World};
use kepler_math::{Pcg32, Quat, Transform, Vec3};
use kepler_physics::limits::{LARGEST, SMALLEST};
use kepler_physics::{Body, Heights, Hit, Motion, Physics, QueryError, Shape};
use std::cell::RefMut;
use std::collections::BTreeMap;

#[path = "../examples/query_digest.rs"]
mod query_digest;
use query_digest::{Scene, TICKS, digest};

fn world() -> World {
    Scene::empty()
}

fn physics(world: &World) -> RefMut<'_, Physics> {
    world.part_mut(Physics::NAME)
}

fn add(world: &mut World, shape: Shape, motion: Motion, position: Vec3) -> Entity {
    let e = world.spawn();
    physics(world).add_body(e, Body::new(shape, motion, position));
    e
}

fn ball(radius: f32) -> Shape {
    Shape::Sphere { radius }
}

fn cube(half: f32) -> Shape {
    let half = Vec3::new(half, half, half);
    Shape::Box { half }
}

fn at(position: Vec3) -> Transform {
    Transform {
        position,
        ..Transform::default()
    }
}

fn entities(hits: &[Hit]) -> Vec<Entity> {
    hits.iter().map(|h| h.entity).collect()
}

fn close(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-3
}

/// A ball at 4 and a cube at 8, along X. The cube comes first in the world.
fn two() -> (World, Entity, Entity) {
    let mut w = world();
    let far = add(&mut w, cube(1.0), Motion::Static, Vec3::X * 8.0);
    let near = add(&mut w, ball(1.0), Motion::Dynamic, Vec3::X * 4.0);
    (w, near, far)
}

#[test]
fn a_ray_gives_what_it_meets_nearest_first() {
    let (w, near, far) = two();
    let p = physics(&w);
    let hits = p.cast_ray(Vec3::ZERO, Vec3::X * 20.0).unwrap();
    assert_eq!(entities(&hits), [near, far]);
    for (hit, x) in hits.iter().zip([3.0, 7.0]) {
        assert!((hit.distance - x).abs() < 1e-3, "{hit:?}");
        assert!(close(hit.point, Vec3::X * x), "{hit:?}");
        assert!(close(hit.normal, -Vec3::X), "{hit:?}");
    }
    let back = p.cast_ray(Vec3::X * 20.0, Vec3::X * -20.0).unwrap();
    assert_eq!(entities(&back), [far, near]);
    // It ends before the cube, and before both.
    let short = |length| entities(&p.cast_ray(Vec3::ZERO, Vec3::X * length).unwrap());
    assert_eq!(short(6.9), [near]);
    assert_eq!(short(2.9), []);
    assert_eq!(p.cast_ray(Vec3::Y * 3.0, Vec3::X * 20.0), Ok(vec![]));
}

#[test]
fn a_shape_meets_things_earlier_than_a_ray() {
    let (w, near, far) = two();
    let p = physics(&w);
    let cast = |shape, from| p.cast_shape(&shape, at(from), Vec3::X * 20.0).unwrap();
    let hits = cast(ball(0.5), Vec3::ZERO);
    assert_eq!(entities(&hits), [near, far]);
    for (hit, distance) in hits.iter().zip([2.5, 6.5]) {
        assert!((hit.distance - distance).abs() < 1e-3, "{hit:?}");
        assert!(close(hit.point, Vec3::X * (distance + 0.5)), "{hit:?}");
        assert!(close(hit.normal, -Vec3::X), "{hit:?}");
    }
    assert_eq!(cast(ball(0.5), Vec3::Y * 1.6), []);
    assert_eq!(cast(ball(0.7), Vec3::Y * 1.6).len(), 2);
    // Turned by 45 degrees, a corner comes first.
    let turned = Transform {
        position: Vec3::ZERO,
        rotation: Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_4),
    };
    let hits = p.cast_shape(&cube(0.5), turned, Vec3::X * 20.0).unwrap();
    assert!((hits[0].distance - (3.0 - 0.5f32.sqrt())).abs() < 1e-3);
}

#[test]
fn an_overlap_gives_what_the_shape_touches() {
    let (w, near, far) = two();
    let p = physics(&w);
    let around = |x, shape| p.overlap(&shape, at(Vec3::X * x)).unwrap();
    assert_eq!(around(6.0, ball(0.9)), []);
    assert_eq!(around(6.0, cube(1.1)), [far, near], "in the order of ids");
    assert_eq!(around(4.0, ball(0.1)), [near], "inside");
    // The bounds overlap, but not the shapes.
    let corner = Vec3::new(5.0, 1.0, 1.0);
    assert_eq!(p.overlap(&ball(0.3), at(corner)), Ok(vec![]));
}

#[test]
fn a_start_inside_is_at_distance_zero_whatever_the_direction() {
    let (w, near, _) = two();
    let p = physics(&w);
    let start = Vec3::X * 4.5;
    for motion in [Vec3::X, -Vec3::X, Vec3::Y] {
        let ray = p.cast_ray(start, motion).unwrap();
        let shape = p.cast_shape(&ball(0.1), at(start), motion).unwrap();
        for hits in [&ray, &shape] {
            assert_eq!(entities(hits), [near]);
            assert_eq!((hits[0].distance, hits[0].normal), (0.0, -motion));
        }
        assert_eq!(ray[0].point, start);
    }
}

/// Jolt keeps characters out of its tree.
#[test]
fn characters_are_found_where_they_are_now() {
    let (mut w, near, far) = two();
    let walker = w.spawn();
    let mut p = physics(&w);
    p.add_character(walker, Vec3::ZERO);
    let ray = |p: &Physics| p.cast_ray(Vec3::X * -2.0, Vec3::X * 20.0).unwrap();
    let hits = ray(&p);
    assert_eq!(entities(&hits), [walker, near, far]);
    assert!((hits[0].distance - 1.65).abs() < 1e-3);
    assert!(close(hits[0].normal, -Vec3::X));
    assert_eq!(p.overlap(&ball(0.1), at(Vec3::Y * 0.8)), Ok(vec![walker]));
    assert_eq!(p.overlap(&ball(0.1), at(Vec3::Y * 1.0)), Ok(vec![]));
    let down = p.cast_shape(&ball(0.1), at(Vec3::Y * 3.0), Vec3::Y * -5.0);
    assert_eq!(entities(&down.unwrap()), [walker]);

    (0..30).for_each(|_| p.step(&BTreeMap::from([(walker, [0.0, 5.0])])));
    assert!(!entities(&ray(&p)).contains(&walker), "it walked away");
    let place = p.transform(walker).unwrap();
    assert_eq!(p.overlap(&ball(0.1), place), Ok(vec![walker]));
    p.remove_character(walker);
    assert_eq!(p.overlap(&ball(0.1), place), Ok(vec![]));
}

#[test]
fn terrain_is_a_surface_with_two_sides() {
    let mut w = world();
    let flat = Shape::Terrain(Heights::new(8, 1.0, vec![2.0; 64]).unwrap());
    let ground = add(&mut w, flat, Motion::Static, Vec3::ZERO);
    let p = physics(&w);
    for (y, up) in [(5.0, Vec3::Y), (-1.0, -Vec3::Y)] {
        let from = Vec3::new(0.3, y, 0.2);
        let ray = p.cast_ray(from, up * -10.0).unwrap();
        let shape = p.cast_shape(&ball(0.5), at(from), up * -10.0).unwrap();
        for (hits, distance) in [(ray, 3.0), (shape, 2.5)] {
            assert_eq!(entities(&hits), [ground]);
            assert!((hits[0].distance - distance).abs() < 1e-2, "{hits:?}");
            assert!((hits[0].point.y - 2.0).abs() < 1e-2, "{hits:?}");
            assert!(close(hits[0].normal, up), "{hits:?}");
        }
    }
    assert_eq!(p.overlap(&ball(0.5), at(Vec3::Y * 2.3)), Ok(vec![ground]));
    assert_eq!(p.overlap(&ball(0.5), at(Vec3::Y * 1.0)), Ok(vec![]));
}

/// Only a normal that faces away from the ray turns around. One across the ray stays as it is.
#[test]
fn a_ray_that_grazes_a_ball_keeps_its_normal() {
    let mut w = world();
    let target = add(&mut w, ball(1.0), Motion::Static, Vec3::ZERO);
    let p = physics(&w);
    let hits = p
        .cast_ray(Vec3::new(-5.0, 1.0, 0.0), Vec3::X * 10.0)
        .unwrap();
    assert_eq!(entities(&hits), [target]);
    assert_eq!(hits[0].normal, Vec3::Y, "{hits:?}");
}

/// Jolt finds these in the order of its tree, which differs between the worlds.
#[test]
fn what_is_equally_near_comes_in_the_order_of_ids() {
    let orders: [[usize; 6]; 3] = [[0, 1, 2, 3, 4, 5], [5, 4, 3, 2, 1, 0], [3, 0, 5, 1, 4, 2]];
    for order in orders {
        let mut w = world();
        let all: Vec<Entity> = (0..6).map(|_| w.spawn()).collect();
        for i in order {
            // The last one is a character of the same size.
            if i == 5 {
                physics(&w).add_character(all[i], Vec3::ZERO);
            } else {
                let shape = Shape::Capsule {
                    half: 0.5,
                    radius: 0.35,
                };
                physics(&w).add_body(all[i], Body::new(shape, Motion::Static, Vec3::ZERO));
            }
        }
        let saved = w.save().unwrap();
        let mut restored = world();
        restored.load(&saved).unwrap();
        for w in [&w, &restored] {
            let p = physics(w);
            let from = Vec3::X * -3.0;
            let ray = p.cast_ray(from, Vec3::X * 9.0).unwrap();
            let shape = p.cast_shape(&ball(0.2), at(from), Vec3::X * 9.0).unwrap();
            for hits in [ray, shape] {
                assert!(hits.iter().all(|h| h.distance == hits[0].distance));
                assert_eq!(entities(&hits), all, "{order:?}");
            }
            assert_eq!(p.overlap(&ball(0.2), at(Vec3::ZERO)), Ok(all.clone()));
        }
    }
}

/// Also between steps, right after bodies came and went.
#[test]
fn answers_are_the_same_after_a_restore_at_any_tick() {
    let mut scene = Scene::start();
    let mut saved = Vec::new();
    for tick in 0..TICKS {
        scene.tick(tick);
        saved.push((scene.world.save().unwrap(), scene.ask(7)));
    }
    assert!(saved.iter().all(|(_, answers)| answers.len() > 400));
    // Back in time, into a world with other bodies and another tree.
    for (tick, (snapshot, answers)) in saved.iter().enumerate().rev() {
        scene.world.load(snapshot).unwrap();
        assert!(scene.ask(7) == *answers, "tick {tick}, this world");
        scene.world = Scene::empty();
        scene.world.load(snapshot).unwrap();
        assert!(scene.ask(7) == *answers, "tick {tick}, a new world");
    }
}

/// A part whose snapshot can't be loaded if it says so.
struct Gate {
    refuses: bool,
}

/// Loads after the physics, so that Jolt has the other bodies already when this refuses.
const GATE: &str = "test.gate";

impl Part for Gate {
    fn save(&self, out: &mut Writer) -> Result<(), CodecError> {
        out.value(&self.refuses)
    }
    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError> {
        self.refuses = input.value()?;
        if self.refuses {
            return Err(CodecError::Invalid("the gate is closed".into()));
        }
        Ok(())
    }
}

/// Such a load gives Jolt the bodies of the snapshot, and then those from before again.
#[test]
fn answers_are_the_same_after_a_refused_load() {
    const { assert!(Physics::NAME.as_bytes()[0] < GATE.as_bytes()[0]) };
    let [mut scene, mut quiet, mut other] = [false, false, true].map(|refuses| {
        let mut scene = Scene::start();
        scene.world.add_part(GATE, Gate { refuses });
        scene
    });
    // Other bodies, in other places, some with the ids of ours.
    (1..50).for_each(|tick| other.tick(tick));
    let refused = other.world.save().unwrap();
    for tick in 0..TICKS {
        scene.tick(tick);
        quiet.tick(tick);
        let answers = scene.ask(7);
        assert!(answers != other.ask(7), "tick {tick}");
        match scene.world.load(&refused) {
            Err(Error::Codec { part, .. }) => assert_eq!(part, GATE),
            result => panic!("tick {tick}: {result:?}"),
        }
        assert!(scene.ask(7) == answers, "tick {tick}");
        assert_eq!(scene.world.hash(), quiet.world.hash(), "tick {tick}");
    }
}

#[test]
fn a_query_changes_nothing() {
    let (mut asked, mut quiet) = (Scene::start(), Scene::start());
    for tick in 0..TICKS {
        asked.tick(tick);
        quiet.tick(tick);
        let before = asked.world.save().unwrap();
        assert_eq!(asked.ask(u64::from(tick)), asked.ask(u64::from(tick)));
        assert_eq!(asked.world.save().unwrap(), before, "tick {tick}");
        assert_eq!(asked.world.hash(), quiet.world.hash(), "tick {tick}");
    }
}

/// CI runs this on Linux x64, and people on macOS arm64. How to get the number from wasm is in
/// `examples/query_digest.rs`. If you change the scene, take the new number from all of them.
#[test]
fn answers_have_the_same_bits_on_every_platform() {
    assert_eq!(format!("{:016x}", digest()), "b51b8f030ce998b7");
}

#[test]
fn bad_input_is_an_error() {
    let (w, ..) = two();
    let p = physics(&w);
    let shape = ball(0.5);
    let (origin, along) = (Vec3::ZERO, Vec3::X * 20.0);
    let refused = |from: Vec3, motion: Vec3| {
        let ray = p.cast_ray(from, motion).unwrap_err();
        assert_eq!(p.cast_shape(&shape, at(from), motion), Err(ray));
        ray
    };
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            // Zero times infinity is a NaN, so all parts are bad.
            let bad = axis * bad;
            assert_eq!(refused(bad, along), QueryError::NonFinite);
            assert_eq!(refused(origin, bad), QueryError::NonFinite);
            assert_eq!(p.overlap(&shape, at(bad)), Err(QueryError::NonFinite));
        }
        let mut turned = at(origin);
        turned.rotation.w = bad;
        assert_eq!(p.overlap(&shape, turned), Err(QueryError::NonFinite));
        assert_eq!(
            p.overlap(&ball(bad), at(origin)),
            Err(QueryError::NonFinite)
        );
    }
    let invalid = |e: QueryError| assert!(matches!(e, QueryError::Invalid(_)), "{e}");
    for motion in [0.0, 1.0e-30, SMALLEST * 0.9, LARGEST * 1.1, f32::MAX] {
        invalid(refused(origin, Vec3::X * motion));
    }
    invalid(refused(Vec3::Y * -LARGEST * 1.1, along));
    invalid(refused(Vec3::Y * f32::MAX, along));
    let terrain = Shape::Terrain(Heights::new(4, 1.0, vec![0.0; 16]).unwrap());
    let flat = Shape::Box {
        half: Vec3::new(1.0, 0.0, 1.0),
    };
    for shape in [terrain, flat, ball(-1.0), ball(0.0), ball(LARGEST * 1.1)] {
        invalid(p.overlap(&shape, at(origin)).unwrap_err());
        invalid(p.cast_shape(&shape, at(origin), along).unwrap_err());
    }
    let mut long = at(origin);
    long.rotation.x = 1.0;
    invalid(p.overlap(&shape, long).unwrap_err());
    invalid(p.overlap(&shape, at(Vec3::X * f32::MAX)).unwrap_err());
}

/// Small turned things, in places that an `f32` has exactly both near the origin and far from it.
#[test]
fn answers_far_from_the_origin_are_those_near_it() {
    const STEP: f32 = 1.0 / 128.0;
    fn place(random: &mut Pcg32, steps: i64) -> Vec3 {
        let mut one = || {
            let n = random.next_int(-steps, steps + 1).unwrap();
            f32::from(i16::try_from(n).unwrap()) * STEP
        };
        Vec3::new(one(), one(), one())
    }
    fn turned(random: &mut Pcg32) -> Quat {
        let angle = place(random, 400).x;
        Quat::from_axis_angle(place(random, 128) + Vec3::Y * 1.5, angle)
    }
    fn shape(i: u16) -> Shape {
        let size = [SMALLEST, 0.004, 0.03, 0.2][usize::from(i / 3 % 4)];
        match i % 3 {
            0 => ball(size),
            1 => Shape::Box {
                half: Vec3::new(size, 0.1, 0.05),
            },
            _ => Shape::Capsule {
                half: 0.1,
                radius: size,
            },
        }
    }
    type Answers = (Vec<Hit>, Vec<Hit>, Vec<Entity>);
    let ask = |far: Vec3| -> Vec<Answers> {
        let mut random = Pcg32::new(1, 0);
        let mut w = world();
        let mut places = Vec::new();
        for i in 0..60 {
            let e = w.spawn();
            let place = place(&mut random, 200);
            let mut body = Body::new(shape(i), Motion::Static, far + place);
            body.at.rotation = turned(&mut random);
            physics(&w).add_body(e, body);
            places.push(place);
        }
        let heights = (0..64u16).map(|i| f32::from(i * 5 % 7) * 0.1).collect();
        let mut ground = Body::new(
            Shape::Terrain(Heights::new(8, 0.5, heights).unwrap()),
            Motion::Static,
            far - Vec3::Y,
        );
        ground.at.rotation = turned(&mut random);
        let e = w.spawn();
        physics(&w).add_body(e, ground);
        let walker = w.spawn();
        physics(&w).add_character(walker, far + Vec3::X * 2.0);
        let p = physics(&w);
        (0..3000u16)
            .map(|i| {
                // Next to a body or a bit away, and then towards one.
                let body = places[usize::from(i) % places.len()];
                let steps = if i % 2 == 0 { 12 } else { 250 };
                let start = body + place(&mut random, steps);
                let motion = (body - start) * 1.5 + Vec3::X * SMALLEST;
                let from = Transform {
                    position: far + start,
                    rotation: turned(&mut random),
                };
                let shape = shape(i / 7);
                (
                    p.cast_ray(from.position, motion).unwrap(),
                    p.cast_shape(&shape, from, motion).unwrap(),
                    p.overlap(&shape, from).unwrap(),
                )
            })
            .collect()
    };
    let near = ask(Vec3::ZERO);
    let count = |of: fn(&Answers) -> usize| near.iter().map(of).sum::<usize>();
    let counts = [
        count(|a| a.0.len()),
        count(|a| a.1.len()),
        count(|a| a.2.len()),
    ];
    assert!(counts.iter().all(|&n| n > 500), "{counts:?}");
    for far in [
        Vec3::new(99_990.0, -99_990.0, 99_990.0),
        Vec3::new(-70_001.0, 3.0, 88_888.0),
    ] {
        for (i, (near, there)) in near.iter().zip(ask(far)).enumerate() {
            for (kind, near, there) in [("ray", &near.0, &there.0), ("shape", &near.1, &there.1)] {
                assert_eq!(entities(near), entities(there), "{kind} {i}, {far:?}");
                for (a, b) in near.iter().zip(there) {
                    let same = (a.distance, a.normal) == (b.distance, b.normal);
                    assert!(same, "{kind} {i}, {far:?}: {a:?} {b:?}");
                    // The nearest that an `f32` has out there.
                    let off = b.point - far - a.point;
                    let most = [off.x, off.y, off.z].map(f32::abs);
                    assert!(most.iter().all(|&v| v < 0.51 * STEP), "{kind} {i}: {off:?}");
                }
            }
            assert_eq!(near.2, there.2, "overlap {i}, {far:?}");
        }
    }
}

/// Shapes, places and motions from the ends of their ranges.
#[test]
fn extreme_queries_give_finite_answers() {
    struct Pick(Pcg32);
    impl Pick {
        fn one_of(&mut self, options: &[f32]) -> f32 {
            let count = i64::try_from(options.len()).unwrap();
            options[usize::try_from(self.0.next_int(0, count).unwrap()).unwrap()]
        }
        fn vec(&mut self, options: &[f32]) -> Vec3 {
            let [x, y, z] = [(); 3].map(|()| self.one_of(options));
            Vec3::new(x, y, z)
        }
        fn shape(&mut self) -> Shape {
            const SIZES: [f32; 6] = [SMALLEST, 0.04, 0.5, 3.0, 1000.0, LARGEST];
            let half = self.vec(&SIZES);
            match self.one_of(&[0.0, 1.0, 2.0]) {
                0.0 => Shape::Box { half },
                1.0 => ball(half.x),
                _ => Shape::Capsule {
                    half: half.x,
                    radius: half.y,
                },
            }
        }
        fn place(&mut self) -> Transform {
            const PLACES: [f32; 8] = [0.0, 0.0, 0.3, -0.5, 1.0, -30.0, LARGEST, -LARGEST];
            let half = 0.5f32.sqrt();
            let mut place = at(self.vec(&PLACES));
            if self.one_of(&[0.0, 1.0]) == 0.0 {
                place.rotation = Quat {
                    x: half,
                    y: 0.5,
                    z: 0.0,
                    w: 0.5,
                };
            }
            place
        }
        fn motion(&mut self) -> Vec3 {
            const PARTS: [f32; 8] = [0.0, 0.0, 1.0e-30, SMALLEST, -1.0, 5.0, LARGEST, -LARGEST];
            self.vec(&PARTS) + Vec3::Y * SMALLEST
        }
    }
    let mut found = [0; 3];
    for round in 0..400 {
        let mut pick = Pick(Pcg32::new(round, 0));
        let mut w = world();
        for _ in 0..6 {
            let e = w.spawn();
            let mut body = Body::new(pick.shape(), Motion::Static, Vec3::ZERO);
            body.at = pick.place();
            physics(&w).add_body(e, body);
        }
        let high = pick.one_of(&[LARGEST, 1.0, 1.0e-30]);
        let heights = (0..64)
            .map(|_| pick.one_of(&[-high, 0.0, 0.3 * high, high]))
            .collect();
        let spacing = pick.one_of(&[SMALLEST, 1.0, LARGEST / 3.5]);
        let terrain = Shape::Terrain(Heights::new(8, spacing, heights).unwrap());
        add(&mut w, terrain, Motion::Static, Vec3::ZERO);
        let walker = w.spawn();
        physics(&w).add_character(walker, pick.place().position);

        let p = physics(&w);
        for _ in 0..50 {
            let (shape, from, motion) = (pick.shape(), pick.place(), pick.motion());
            let ray = p.cast_ray(from.position, motion).unwrap();
            let cast = p.cast_shape(&shape, from, motion).unwrap();
            for hit in ray.iter().chain(&cast) {
                let say = || format!("round {round}: {shape:?} {from:?} {motion:?} {hit:?}");
                assert!((0.0..=motion.length()).contains(&hit.distance), "{}", say());
                assert!(hit.point.is_finite(), "{}", say());
                assert!((hit.normal.length() - 1.0).abs() < 1e-3, "{}", say());
            }
            found[0] += ray.len();
            found[1] += cast.len();
            found[2] += p.overlap(&shape, from).unwrap().len();
        }
    }
    assert!(found.iter().all(|&n| n > 10_000), "{found:?}");
}
