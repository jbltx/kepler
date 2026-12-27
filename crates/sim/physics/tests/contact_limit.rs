//! More contacts than Jolt has room for: an error, not a panic.

use kepler_ecs::{Entity, Error, Schedule, World};
use kepler_math::Vec3;
use kepler_physics::{Body, Motion, Physics, Shape};
use std::collections::BTreeMap;

fn physics(world: &World) -> std::cell::RefMut<'_, Physics> {
    world.part_mut(Physics::NAME)
}

/// A floor, with `side` × `side` × `layers` boxes packed side by side on it. Returns the top one.
fn crowd(world: &mut World, side: u16, layers: u16) -> Entity {
    let mut last = None;
    let floor = world.spawn();
    let half = Vec3::new(200.0, 1.0, 200.0);
    let at = Vec3::Y * -1.0;
    let floor_body = Body::new(Shape::Box { half }, Motion::Static, at);
    physics(world).add_body(floor, floor_body);
    let half = Vec3::new(0.5, 0.5, 0.5);
    for x in 0..side {
        for z in 0..side {
            for y in 0..layers {
                let at = Vec3::new(f32::from(x), f32::from(y) + 0.5, f32::from(z));
                let e = world.spawn();
                physics(world).add_body(e, Body::new(Shape::Box { half }, Motion::Dynamic, at));
                last = Some(e);
            }
        }
    }
    last.expect("at least one box")
}

fn step(world: &mut World) {
    physics(world).step(&BTreeMap::new());
}

#[test]
fn too_many_contacts_is_an_error_until_a_load() {
    let mut world = World::new();
    world.add_part(Physics::NAME, Physics::default());
    let good = world.save().unwrap();
    let top = crowd(&mut world, 16, 16);
    // A valid state, so a snapshot of it loads.
    let crowded = world.save().unwrap();
    let mut schedule = Schedule::new();
    schedule.add("crowd", step).add("later", |_| ());

    let assert_crowded = |result: Result<(), Error>| match result {
        Err(Error::Codec {
            system,
            part,
            error,
        }) => {
            assert_eq!(system, "crowd", "the system that stepped");
            assert_eq!(part, Physics::NAME);
            assert!(error.to_string().contains("contacts"), "{error}");
        }
        other => panic!("{other:?}"),
    };
    assert_crowded(schedule.tick(&mut world));
    assert_eq!(world.tick(), 0, "the tick stops at the error");
    assert!(world.save().is_err());
    assert!(world.hash().is_err());

    // The refused world stays as it is.
    let probe = |world: &World| {
        let p = physics(world);
        (p.transform(top), p.velocity(top))
    };
    let before = probe(&world);
    step(&mut world);
    assert_eq!(probe(&world), before);

    world.load(&good).unwrap();
    assert_eq!(world.save().unwrap(), good, "a load repairs it");
    schedule.tick(&mut world).unwrap();

    // The snapshot fails the same way in a new world.
    let mut other = World::new();
    other.add_part(Physics::NAME, Physics::default());
    other.load(&crowded).unwrap();
    assert_crowded(schedule.tick(&mut other));
    assert_eq!(probe(&other), before);
}
