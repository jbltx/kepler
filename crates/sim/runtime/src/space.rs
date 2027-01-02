//! What a block system asks about bodies and space (decision 0013): the runtime answers from its
//! physics, which holds a body for each body of the project.

use kepler_ecs::{Entity, World};
use kepler_math::{Quat, Transform, Vec3};
use kepler_physics::limits::SMALLEST;
use kepler_physics::{Physics, QueryError, SetError, Shape};
use kepler_script::{Ask, Error};

use crate::scene::small;

fn vector(n: &[f64]) -> Vec3 {
    Vec3::new(small(n[0]), small(n[1]), small(n[2]))
}

fn wide(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z].map(f64::from)
}

fn numbers(values: impl IntoIterator<Item = f64>) -> Vec<u8> {
    values.into_iter().flat_map(f64::to_le_bytes).collect()
}

fn entities(found: &[Entity]) -> Vec<u8> {
    found
        .iter()
        .flat_map(|e| e.to_bits().to_le_bytes())
        .collect()
}

fn refused(error: QueryError) -> Error {
    Error::Query(error.to_string())
}

/// Checks the count of numbers, so that a script built for another question fails clearly.
fn count(numbers: &[f64], wanted: usize) -> Result<(), Error> {
    if numbers.len() == wanted {
        Ok(())
    } else {
        Err(Error::Query(format!(
            "it takes {wanted} numbers, not {}",
            numbers.len()
        )))
    }
}

fn set(entity: Entity, result: Result<(), SetError>) -> Result<Vec<u8>, Error> {
    match result {
        Ok(()) => Ok(vec![]),
        Err(SetError::NoBody) => Err(Error::NoBody(entity.to_string())),
        Err(why) => Err(Error::Query(why.to_string())),
    }
}

fn pose(physics: &Physics, entity: Entity) -> Result<Transform, Error> {
    physics
        .transform(entity)
        .ok_or_else(|| Error::NoBody(entity.to_string()))
}

/// The [`kepler_script::Space`] of the runtime.
pub(crate) fn answer(
    world: &World,
    ask: Ask,
    entity: Entity,
    other: Entity,
    n: &[f64],
) -> Result<Vec<u8>, Error> {
    // Mutable for the setters. No system runs beside this one, so nothing else holds it.
    let mut physics = world.part_mut::<Physics>(Physics::NAME);
    match ask {
        Ask::Transform => {
            count(n, 0)?;
            let at = pose(&physics, entity)?;
            let q = at.rotation;
            let rotation = [q.x, q.y, q.z, q.w].map(f64::from);
            Ok(numbers(wide(at.position).into_iter().chain(rotation)))
        }
        Ask::Velocity => {
            count(n, 0)?;
            let velocity = physics.velocity(entity);
            let velocity = velocity.ok_or_else(|| Error::NoBody(entity.to_string()))?;
            Ok(numbers(wide(velocity)))
        }
        Ask::OverlapSphere => {
            count(n, 4)?;
            let shape = Shape::Sphere {
                radius: small(n[3]),
            };
            let at = Transform {
                position: vector(n),
                rotation: Quat::IDENTITY,
            };
            Ok(entities(&physics.overlap(&shape, at).map_err(refused)?))
        }
        Ask::OverlapBox => {
            count(n, 10)?;
            let shape = Shape::Box {
                half: vector(&n[3..]),
            };
            let rotation = Quat {
                x: small(n[6]),
                y: small(n[7]),
                z: small(n[8]),
                w: small(n[9]),
            };
            let at = Transform {
                position: vector(n),
                rotation,
            };
            Ok(entities(&physics.overlap(&shape, at).map_err(refused)?))
        }
        Ask::OverlapCone => {
            count(n, 8)?;
            Ok(entities(&cone(&physics, n)?))
        }
        Ask::Ray => {
            count(n, 6)?;
            let hits = physics.cast_ray(vector(n), vector(&n[3..]));
            let hits = hits.map_err(refused)?;
            let mut bytes = Vec::with_capacity(hits.len() * 64);
            for hit in hits {
                bytes.extend(hit.entity.to_bits().to_le_bytes());
                let rest = [f64::from(hit.distance)]
                    .into_iter()
                    .chain(wide(hit.point))
                    .chain(wide(hit.normal));
                bytes.extend(numbers(rest));
            }
            Ok(bytes)
        }
        Ask::Sight => {
            count(n, 0)?;
            let from = pose(&physics, entity)?.position;
            let to = pose(&physics, other)?.position;
            // Centres too close for a ray: each body holds the other's centre, so it sees it.
            if entity == other || (to - from).length() < SMALLEST {
                return Ok(vec![1]);
            }
            let hits = physics.cast_ray(from, to - from).map_err(refused)?;
            // The ray starts inside `from`, which it always meets.
            let first = hits.iter().find(|hit| hit.entity != entity);
            Ok(vec![u8::from(first.is_some_and(|hit| hit.entity == other))])
        }
        Ask::SetTransform => {
            count(n, 7)?;
            let at = Transform {
                position: vector(n),
                rotation: Quat {
                    x: small(n[3]),
                    y: small(n[4]),
                    z: small(n[5]),
                    w: small(n[6]),
                },
            };
            set(entity, physics.set_transform(entity, at))
        }
        Ask::SetVelocity => {
            count(n, 3)?;
            set(entity, physics.set_velocity(entity, vector(n)))
        }
        Ask::SetAngularVelocity => {
            count(n, 3)?;
            set(entity, physics.set_angular_velocity(entity, vector(n)))
        }
    }
}

/// The entities whose centres are in the cone: those of a sphere around the apex, as far as the
/// cone is long, whose centres are at most the half angle off its direction.
fn cone(physics: &Physics, n: &[f64]) -> Result<Vec<Entity>, Error> {
    use kepler_math::f64::{atan2, sqrt};
    let (apex, direction, length, half_angle) =
        ([n[0], n[1], n[2]], [n[3], n[4], n[5]], n[6], n[7]);
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let along = sqrt(dot(direction, direction));
    if along == 0.0 {
        return Err(Error::Query("a cone needs a direction".into()));
    }
    if !(0.0..=std::f64::consts::PI).contains(&half_angle) {
        return Err(Error::Query(
            "the half angle of a cone is from 0 to π".into(),
        ));
    }
    let shape = Shape::Sphere {
        radius: small(length),
    };
    let at = Transform {
        position: vector(&apex),
        rotation: Quat::IDENTITY,
    };
    let near = physics.overlap(&shape, at).map_err(refused)?;
    let mut found = Vec::new();
    for entity in near {
        let centre = wide(pose(physics, entity)?.position);
        let to = [0, 1, 2].map(|i| centre[i] - apex[i]);
        let far = sqrt(dot(to, to));
        // The angle itself, not its cosine against a product of lengths: a centre on the axis
        // has no cross product at all, so it stays in a cone of half angle 0.
        let cross = [
            to[1] * direction[2] - to[2] * direction[1],
            to[2] * direction[0] - to[0] * direction[2],
            to[0] * direction[1] - to[1] * direction[0],
        ];
        let off = atan2(sqrt(dot(cross, cross)), dot(to, direction));
        // A centre at the apex has no angle: its dot can be -0, and atan2(0, -0) is π.
        if far <= length && (far == 0.0 || off <= half_angle) {
            found.push(entity);
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_physics::{Body, Motion};

    fn world(at: &[[f32; 3]]) -> (World, Vec<Entity>) {
        let mut world = World::new();
        let mut physics = Physics::default();
        let mut found = Vec::new();
        for &[x, y, z] in at {
            let entity = world.spawn();
            let shape = Shape::Sphere { radius: 0.25 };
            physics.add_body(entity, Body::new(shape, Motion::Static, Vec3::new(x, y, z)));
            found.push(entity);
        }
        world.add_part(Physics::NAME, physics);
        (world, found)
    }

    #[test]
    fn two_bodies_at_one_place_see_each_other() {
        let (world, e) = world(&[[1.0, 2.0, 3.0], [1.0, 2.0, 3.0]]);
        assert_eq!(answer(&world, Ask::Sight, e[0], e[1], &[]), Ok(vec![1]));
        assert_eq!(answer(&world, Ask::Sight, e[1], e[0], &[]), Ok(vec![1]));
    }

    /// The ray goes from one centre to the other, also away from the origin.
    #[test]
    fn a_body_sees_another_off_the_origin_unless_one_is_between() {
        let (clear, e) = world(&[[0.0, 2.0, 0.0], [2.0, 2.0, 0.0]]);
        assert_eq!(answer(&clear, Ask::Sight, e[0], e[1], &[]), Ok(vec![1]));
        let (hidden, e) = world(&[[0.0, 2.0, 0.0], [2.0, 2.0, 0.0], [1.0, 2.0, 0.0]]);
        assert_eq!(answer(&hidden, Ask::Sight, e[0], e[1], &[]), Ok(vec![0]));
    }

    /// Centres `SMALLEST` apart are far enough for a ray, so a third body around them can be first
    /// on its way: at the same distance, the lowest entity is.
    #[test]
    fn centres_the_smallest_length_apart_take_a_ray() {
        let (three, e) = world(&[[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [SMALLEST, 0.0, 0.0]]);
        assert_eq!(answer(&three, Ask::Sight, e[1], e[2], &[]), Ok(vec![0]));
    }

    #[test]
    fn a_body_on_a_slanted_axis_is_in_a_cone_of_no_width() {
        let (world, e) = world(&[[1.0, 1.0, 0.0]]);
        let n = [0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 5.0, 0.0];
        let found = answer(&world, Ask::OverlapCone, e[0], e[0], &n).unwrap();
        assert_eq!(found, entities(&e));
        // Just off the axis, it is out.
        let n = [0.0, 0.0, 0.0, 1.0, 1.001, 0.0, 5.0, 0.0];
        let found = answer(&world, Ask::OverlapCone, e[0], e[0], &n).unwrap();
        assert_eq!(found, Vec::<u8>::new());
    }

    #[test]
    fn a_body_at_the_apex_is_in_a_cone_along_any_direction() {
        let (world, e) = world(&[[1.0, 2.0, 3.0]]);
        for direction in [[1.0, 1.0, 1.0], [-1.0, -1.0, -1.0]] {
            let [x, y, z] = direction;
            let n = [1.0, 2.0, 3.0, x, y, z, 5.0, 0.0];
            let found = answer(&world, Ask::OverlapCone, e[0], e[0], &n).unwrap();
            assert_eq!(found, entities(&e), "direction {direction:?}");
        }
    }

    #[test]
    fn a_setter_takes_its_numbers_and_refuses_what_physics_refuses() {
        let (world, e) = world(&[[0.0, 0.0, 0.0]]);
        let query = |r: Result<Vec<u8>, Error>| match r {
            Err(Error::Query(why)) => why,
            other => panic!("{other:?}"),
        };
        let wrong = answer(&world, Ask::SetTransform, e[0], e[0], &[0.0; 6]);
        assert_eq!(query(wrong), "it takes 7 numbers, not 6");
        let wrong = answer(&world, Ask::SetVelocity, e[0], e[0], &[0.0; 4]);
        assert_eq!(query(wrong), "it takes 3 numbers, not 4");
        let wrong = answer(&world, Ask::SetAngularVelocity, e[0], e[0], &[0.0; 2]);
        assert_eq!(query(wrong), "it takes 3 numbers, not 2");
        let still = answer(&world, Ask::SetAngularVelocity, e[0], e[0], &[0.0; 3]);
        assert_eq!(query(still), "a static body doesn't move");
        // Finite as f64, infinite as f32.
        let far = [1.0e300, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        let far = answer(&world, Ask::SetTransform, e[0], e[0], &far);
        assert_eq!(query(far), "a NaN or an infinity");
        let turned = [1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0];
        assert_eq!(
            answer(&world, Ask::SetTransform, e[0], e[0], &turned),
            Ok(vec![])
        );
        let at = world.part::<Physics>(Physics::NAME).transform(e[0]);
        assert_eq!(at.unwrap().position, Vec3::new(1.0, 2.0, 3.0));
    }
}
