//! Values at the ends of their ranges, and just past them.

use kepler_ecs::{Entity, World};
use kepler_math::{Pcg32, Quat, Vec3};
use kepler_physics::limits::{
    FASTEST, HIGHEST_SURFACE, LARGEST, LARGEST_LEVERAGE, LARGEST_MOVING, LARGEST_PROPORTION,
    SMALLEST, STRONGEST_GRAVITY,
};
use kepler_physics::{Body, Heights, Joint, Motion, Physics, Shape};
use std::collections::BTreeMap;
use std::f32::consts::PI;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// The sum over the axes of `mass * arm² / inertia`.
fn leverage(shape: &Shape, arm: Vec3) -> f32 {
    let inertia = match *shape {
        Shape::Box { half: h } => {
            Vec3::new(
                h.y * h.y + h.z * h.z,
                h.x * h.x + h.z * h.z,
                h.x * h.x + h.y * h.y,
            ) / 3.0
        }
        Shape::Sphere { radius: r } => Vec3::new(0.4, 0.4, 0.4) * (r * r),
        Shape::Capsule { half: h, radius: r } => {
            let across = 0.25 * r * r + h * h / 3.0;
            Vec3::new(across, 0.4 * r * r, across)
        }
        Shape::Terrain(_) => unreachable!("terrain can't move"),
    };
    let about = |a: f32, b: f32, inertia: f32| (a * a + b * b) / inertia;
    about(arm.y, arm.z, inertia.x) + about(arm.x, arm.z, inertia.y) + about(arm.x, arm.y, inertia.z)
}

/// Picks values, mostly from the ends of their ranges.
struct Extremes(Pcg32);

impl Extremes {
    fn one_of<T: Copy>(&mut self, options: &[T]) -> T {
        let at = self
            .0
            .next_int(0, i64::try_from(options.len()).unwrap())
            .unwrap();
        options[usize::try_from(at).unwrap()]
    }

    fn signed(&mut self, limit: f32) -> f32 {
        self.one_of(&[-limit, 0.0, 0.3, limit])
    }

    fn vec(&mut self, limit: f32) -> Vec3 {
        let [x, y, z] = [(); 3].map(|()| self.signed(limit));
        Vec3::new(x, y, z)
    }

    /// As far out as a joint can hold the shape, or 0.5 m, or less.
    fn arm(&mut self, shape: &Shape) -> Vec3 {
        let v = self.vec(1.0);
        if v == Vec3::ZERO {
            return v;
        }
        let v = v / v.dot(v).sqrt();
        let farthest = (LARGEST_LEVERAGE / leverage(shape, v)).sqrt();
        let farthest = kepler_math::f32::min(farthest, LARGEST_MOVING) * 0.9999;
        v * kepler_math::f32::min(farthest, self.one_of(&[LARGEST_MOVING, 0.5]))
    }

    fn shape(&mut self, motion: Motion) -> Shape {
        let (largest, proportion) = match motion {
            Motion::Static => (LARGEST, f32::MAX),
            Motion::Dynamic => (LARGEST_MOVING, LARGEST_PROPORTION * 0.9999),
        };
        // Jolt replaces the inertia of small shapes. At 0.04, a needle keeps its own.
        let mut size = || self.one_of(&[SMALLEST, SMALLEST, 0.04, 0.5, largest]);
        let sizes = [size(), size(), size()];
        let max = kepler_math::f32::max;
        match self.one_of(&[0, 1, 2]) {
            0 => {
                let thinnest = sizes.into_iter().fold(0.0, max) / proportion;
                let [x, y, z] = sizes.map(|s| max(s, thinnest));
                Shape::Box {
                    half: Vec3::new(x, y, z),
                }
            }
            1 => Shape::Sphere { radius: sizes[0] },
            _ => Shape::Capsule {
                half: sizes[0],
                radius: max(sizes[1], sizes[0] / proportion),
            },
        }
    }

    fn terrain(&mut self) -> Shape {
        let high = self.one_of(&[LARGEST, 1.0, 1.0e-30]);
        let heights = (0..64).map(|_| self.signed(high)).collect();
        let spacing = self.one_of(&[SMALLEST, 1.0, LARGEST / 3.5]);
        Shape::Terrain(Heights::new(8, spacing, heights).unwrap())
    }

    fn body(&mut self, near: Vec3) -> Body {
        let motion = self.one_of(&[Motion::Static, Motion::Dynamic, Motion::Dynamic]);
        let shape = match motion {
            Motion::Static if self.one_of(&[true, false]) => self.terrain(),
            _ => self.shape(motion),
        };
        let place = near + self.vec(1.0);
        let far = self.vec(LARGEST);
        let at = |v: f32| kepler_math::f32::clamp(v, -LARGEST, LARGEST);
        let place = self.one_of(&[place, place, place, far]);
        let mut body = Body::new(
            shape,
            motion,
            Vec3::new(at(place.x), at(place.y), at(place.z)),
        );
        let half = 0.5f32.sqrt();
        body.at.rotation = self.one_of(&[
            Quat::IDENTITY,
            Quat {
                x: half,
                y: 0.5,
                z: 0.0,
                w: 0.5,
            },
        ]);
        (body.linear, body.angular) = (self.vec(FASTEST), self.vec(FASTEST));
        body.friction = self.one_of(&[0.0, 1.0e-30, 0.5, HIGHEST_SURFACE]);
        body.restitution = self.one_of(&[0.0, 0.5, HIGHEST_SURFACE]);
        body
    }
}

fn world(gravity: f32) -> World {
    let mut world = World::new();
    world.add_part(Physics::NAME, Physics::new(Vec3::Y * gravity));
    world
}

/// Also covers joints that can't hold, whose impulses would grow until they overflow.
#[test]
fn values_at_the_limits_stay_finite() {
    for round in 0..600 {
        let mut pick = Extremes(Pcg32::new(round, 0));
        let gravity = pick.one_of(&[-9.81, STRONGEST_GRAVITY, -STRONGEST_GRAVITY]);
        let mut w = world(gravity);
        let near = pick.one_of(&[Vec3::ZERO, Vec3::new(1.0, -1.0, 1.0) * LARGEST]);
        let bodies: Vec<(Entity, Body)> = (0..6)
            .map(|_| {
                let (e, body) = (w.spawn(), pick.body(near));
                w.part_mut::<Physics>(Physics::NAME)
                    .add_body(e, body.clone());
                (e, body)
            })
            .collect();
        for pair in bodies.windows(2) {
            let [mut anchor_a, mut anchor_b] = [0, 1].map(|i| match pair[i].1.motion {
                Motion::Static => pick.vec(LARGEST),
                Motion::Dynamic => pick.arm(&pair[i].1.shape),
            });
            if pick.one_of(&[true, false]) {
                (anchor_a, anchor_b) = (anchor_a * 0.001, anchor_b * 0.001);
            }
            let joint = Joint {
                a: pair[0].0,
                b: pair[1].0,
                anchor_a,
                anchor_b,
                cone: pick.one_of(&[0.0, 1.0e-30, 0.5, PI]),
                twist: pick.one_of(&[[0.0, 0.0], [-1.0e-30, 1.0e-30], [-PI, PI], [PI, PI]]),
            };
            w.part_mut::<Physics>(Physics::NAME).add_joint(joint);
        }
        let walker = w.spawn();
        w.part_mut::<Physics>(Physics::NAME)
            .add_character(walker, near);
        let walk = BTreeMap::from([(walker, [pick.signed(FASTEST), pick.signed(FASTEST)])]);
        for tick in 0..40 {
            w.part_mut::<Physics>(Physics::NAME).step(&walk);
            // Loads agree with the calls about what is fine.
            let saved = w
                .save()
                .unwrap_or_else(|e| panic!("round {round}, tick {tick}: {e:?}, {bodies:#?}"));
            if tick % 13 == 0 {
                w.load(&saved)
                    .unwrap_or_else(|e| panic!("round {round}, tick {tick}: {e:?}"));
            }
        }
    }
}

fn ball(motion: Motion, position: Vec3, radius: f32) -> Body {
    Body::new(Shape::Sphere { radius }, motion, position)
}

/// The spacing is finite, the length of the edge isn't.
#[test]
fn terrain_that_overflows_is_refused() {
    let new = |spacing, height| Heights::new(4, spacing, vec![height; 16]);
    assert_eq!(new(f32::MAX, 0.0), None);
    assert_eq!(new(f32::MIN_POSITIVE, 0.0), None);
    // Jolt would take it for a hole.
    assert_eq!(new(1.0, f32::MAX), None);
    assert_eq!(new(LARGEST / 1.4, 0.0), None, "half the edge counts");
    assert!(new(LARGEST / 1.6, LARGEST).is_some());
    assert!(new(SMALLEST, -LARGEST).is_some());
}

/// Every kind of value, once at its limit and once past it.
#[test]
fn calls_refuse_what_is_past_a_limit() {
    type Call = fn(&mut Physics, [Entity; 3], f32);
    fn add(p: &mut Physics, e: Entity, change: impl FnOnce(&mut Body)) {
        let mut body = ball(Motion::Dynamic, Vec3::Y * 9.0, 0.5);
        change(&mut body);
        p.add_body(e, body);
    }
    fn join(p: &mut Physics, a: Entity, b: Entity, anchor_a: Vec3) {
        p.add_joint(Joint {
            a,
            b,
            anchor_a,
            anchor_b: Vec3::ZERO,
            cone: 0.5,
            twist: [0.0, 0.0],
        });
    }
    let calls: [(&str, f32, Call); 13] = [
        ("moving size", LARGEST_MOVING, |p, [.., e], v| {
            add(p, e, |b| b.shape = Shape::Sphere { radius: v });
        }),
        ("fixed size", LARGEST, |p, [.., e], v| {
            p.add_body(e, ball(Motion::Static, Vec3::ZERO, v));
        }),
        ("thin box", LARGEST_PROPORTION, |p, [.., e], v| {
            let half = Vec3::new(0.01 * v, 0.01, 0.01);
            add(p, e, |b| b.shape = Shape::Box { half });
        }),
        ("thin capsule", LARGEST_PROPORTION, |p, [.., e], v| {
            let (half, radius) = (0.01 * v, 0.01);
            add(p, e, |b| b.shape = Shape::Capsule { half, radius });
        }),
        ("position", LARGEST, |p, [.., e], v| {
            add(p, e, |b| b.at.position.x = -v);
        }),
        ("linear", FASTEST, |p, [.., e], v| {
            add(p, e, |b| b.linear.y = -v);
        }),
        ("angular", FASTEST, |p, [.., e], v| {
            add(p, e, |b| b.angular.z = v);
        }),
        ("friction", HIGHEST_SURFACE, |p, [.., e], v| {
            add(p, e, |b| b.friction = v);
        }),
        ("restitution", HIGHEST_SURFACE, |p, [.., e], v| {
            add(p, e, |b| b.restitution = v);
        }),
        ("fixed anchor", LARGEST, |p, [ground, a, _], v| {
            join(p, ground, a, Vec3::X * v);
        }),
        // The ball has a radius of one.
        (
            "moving anchor",
            (LARGEST_LEVERAGE / 5.0).sqrt(),
            |p, [ground, a, _], v| {
                join(p, a, ground, Vec3::X * v);
            },
        ),
        ("character", LARGEST, |p, [.., e], v| {
            p.add_character(e, Vec3::Z * v);
        }),
        ("walk", FASTEST, |p, [.., e], v| {
            p.step(&BTreeMap::from([(e, [0.0, -v])]));
        }),
    ];
    for (name, limit, call) in calls {
        let mut w = world(-9.81);
        let all = [(); 3].map(|()| w.spawn());
        {
            let mut p = w.part_mut::<Physics>(Physics::NAME);
            p.add_body(all[0], ball(Motion::Static, Vec3::ZERO, 1.0));
            p.add_body(all[1], ball(Motion::Dynamic, Vec3::Y * 3.0, 1.0));
        }
        let before = w.save().unwrap();
        for past in [limit * 1.001, f32::MAX] {
            let mut p = w.part_mut::<Physics>(Physics::NAME);
            let call = AssertUnwindSafe(|| call(&mut p, all, past));
            assert!(catch_unwind(call).is_err(), "{name}: {past}");
            drop(p);
            assert_eq!(w.save().unwrap(), before, "{name}: {past}");
        }
        call(&mut w.part_mut(Physics::NAME), all, limit * 0.999);
        let saved = w.save().unwrap();
        w.load(&saved).unwrap();
    }
    for past in [STRONGEST_GRAVITY * 1.001, f32::MIN] {
        assert!(catch_unwind(|| Physics::new(Vec3::Y * past)).is_err());
    }
}

/// Jolt has no limit for characters.
#[test]
fn a_character_falls_no_faster_than_the_limit() {
    let mut w = world(-STRONGEST_GRAVITY);
    let walker = w.spawn();
    let mut p = w.part_mut::<Physics>(Physics::NAME);
    p.add_character(walker, Vec3::ZERO);
    (0..1000).for_each(|_| p.step(&BTreeMap::new()));
    assert_eq!(p.velocity(walker).unwrap().y, -FASTEST);
}

/// A joint holds each shape up to its leverage, along each axis and across them, and a large body
/// up to how far from its centre a joint can reach.
#[test]
fn a_joint_holds_each_shape_up_to_its_limit() {
    let shapes = [
        Shape::Box {
            half: Vec3::new(0.5, 1.0, 2.0),
        },
        Shape::Capsule {
            half: 1.5,
            radius: 0.5,
        },
        Shape::Sphere { radius: 0.7 },
    ];
    let directions = [
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        Vec3::new(0.3, 0.5, 0.8),
        Vec3::new(-0.8, 0.5, -0.3),
    ];
    let mut cases = Vec::new();
    for shape in &shapes {
        for d in directions {
            let d = d / d.dot(d).sqrt();
            let reach = (LARGEST_LEVERAGE / leverage(shape, d)).sqrt();
            assert!(reach < LARGEST_MOVING * 0.9, "{shape:?}");
            cases.push((shape.clone(), d * reach));
        }
    }
    // The leverage of this one is far from its limit.
    let large = Shape::Sphere { radius: 50.0 };
    let d = Vec3::new(1.0, 1.0, 1.0) / 3.0f32.sqrt();
    assert!(leverage(&large, d * LARGEST_MOVING) < LARGEST_LEVERAGE / 2.0);
    cases.push((large, d * LARGEST_MOVING));

    for (shape, limit) in cases {
        for (scale, holds) in [(0.999, true), (1.001, false)] {
            let mut w = world(-9.81);
            let [ground, load] = [(); 2].map(|()| w.spawn());
            let mut p = w.part_mut::<Physics>(Physics::NAME);
            p.add_body(ground, ball(Motion::Static, Vec3::ZERO, 1.0));
            p.add_body(
                load,
                Body::new(shape.clone(), Motion::Dynamic, Vec3::Y * 200.0),
            );
            let joint = Joint {
                a: load,
                b: ground,
                anchor_a: limit * scale,
                anchor_b: Vec3::ZERO,
                cone: 0.5,
                twist: [0.0, 0.0],
            };
            let added = catch_unwind(AssertUnwindSafe(|| p.add_joint(joint)));
            assert_eq!(added.is_ok(), holds, "{shape:?} at {}", scale);
        }
    }
}
