//! Reads the state streams of Jolt before Jolt does.
//!
//! Jolt trusts them: it follows any count, wakes any body and copies any byte into a `bool`. So a
//! snapshot that somebody made could crash it. This follows the `SaveState` functions of the pinned
//! Jolt field by field, in the same order, and accepts only what a run can lead to, or what is
//! harmless. If an update of Jolt changes them, no save loads any more and the tests fail.
//!
//! The codec does the rest: no NaN, a `bool` is 0 or 1, and nothing is read past the end.

use super::{MAX_CONTACTS, MAX_HITS, MAX_PAIRS, SLOT_BITS, SLOT_MASK, Structure};
use crate::limits::{self, FASTEST, LARGEST_IMPULSE};
use crate::{Motion, TICK};
use kepler_ecs::codec::{CodecError, Reader};
use kepler_math::{Quat, Vec3};

/// Jolt's `EStateRecorderState::All`.
const ALL: u8 = 15;
/// Jolt's `ContactConstraintManager::MaxContactPoints`, the size of arrays on its stack.
const MAX_POINTS: u16 = 4;
/// Where bodies touch, seen from each. Jolt squares it, which overflows beyond this. A tighter limit
/// would refuse real worlds: with shapes of very different sizes, Jolt can be this far off. Of 1.6
/// million states of worlds as in `tests/limits.rs`, the farthest had 1.05e19.
const FARTHEST_CONTACT: f32 = 1.8e19;
/// The impulse of a contact. The largest in those worlds was 2.6e19.
const LARGEST_CONTACT_IMPULSE: f32 = 1.0e22;

/// Of a body that can move.
type Movement = (
    Vec3,          // Linear velocity.
    Vec3,          // Angular velocity.
    [f32; 6],      // Force and torque.
    [[f32; 4]; 3], // Spheres that tell whether it rests: centre and radius.
    f32,           // For how long it has rested.
    bool,          // Whether it can sleep.
);
/// Of two bodies that were close in the last step.
type Pair = (
    [u32; 2], // The bodies.
    Vec3,     // From one to the other.
    [f32; 3], // The rotation between them, without `w`.
    u32,      // The number of manifolds.
);
/// Where a part of one body touches a part of another.
type Manifold = (
    [u32; 4], // Body and part of its shape, twice.
    u16,      // The number of points.
    Vec3,     // Normal.
    [f32; 3], // Impulses of friction.
);
type Point = (
    [f32; 6], // Position on each body.
    f32,      // Impulse.
);
type JointState = (
    u32,      // Place in the list.
    bool,     // Whether it is on.
    [f32; 6], // Impulses: three for the position, two for the swing, one for the twist.
    [f32; 3], // Impulses of the motors.
    [u32; 2], // States of the motors.
    Vec3,     // Target velocity of the motors.
    Quat,     // Target rotation of the motors.
);

fn require(holds: bool, fault: &str) -> Result<(), CodecError> {
    holds
        .then_some(())
        .ok_or_else(|| CodecError::Invalid(fault.into()))
}

fn is_reachable(v: Vec3) -> bool {
    limits::are_reachable(&[v.x, v.y, v.z])
}

/// Whether `bytes` are the state of a system that holds the objects of `structure`.
pub(super) fn check_system(
    bytes: &[u8],
    gravity: Vec3,
    structure: &Structure,
) -> Result<(), CodecError> {
    let mut input = Reader::new(bytes);
    let (parts, last_step, its_gravity): (u8, f32, Vec3) = input.value()?;
    require(parts == ALL, "a part of Jolt's state is missing")?;
    require(
        last_step == 0.0 || last_step == TICK,
        "the last step had another length",
    )?;
    require(its_gravity == gravity, "Jolt has another gravity")?;
    check_bodies(&mut input, structure)?;
    check_contacts(&mut input, structure)?;
    check_joints(&mut input, structure)?;
    require(input.is_empty(), "bytes left over after Jolt's state")
}

/// Jolt writes all bodies in the order of their slots.
fn check_bodies(input: &mut Reader<'_>, structure: &Structure) -> Result<(), CodecError> {
    let mut bodies: Vec<_> = structure.bodies.values().collect();
    bodies.sort_unstable_by_key(|(id, _)| id & SLOT_MASK);
    let count: u32 = input.value()?;
    require(
        count as usize == bodies.len(),
        "Jolt has another number of bodies",
    )?;
    for (id, body) in bodies {
        let (its_id, active, position, rotation): (u32, bool, Vec3, Quat) = input.value()?;
        require(its_id == *id, "Jolt has another body")?;
        require(
            is_reachable(position) && limits::is_rotation(rotation),
            "a body is where no run leads",
        )?;
        if body.motion == Motion::Static {
            require(!active, "a static body is awake")?;
            continue;
        }
        let (linear, angular, forces, spheres, rested, can_sleep): Movement = input.value()?;
        require(
            limits::within(linear, FASTEST) && limits::within(angular, FASTEST),
            "a body is too fast",
        )?;
        // We never apply any, and a step starts and ends without.
        require(forces == [0.0; 6], "a force acts on a body")?;
        let is_sphere = |s: &[f32; 4]| limits::are_reachable(s) && s[3] >= 0.0;
        require(
            spheres.iter().all(is_sphere)
                && rested >= 0.0
                && limits::are_reachable(&[rested])
                && can_sleep,
            "a body can't rest like that",
        )?;
    }
    Ok(())
}

/// The contacts of the last step, sorted. Jolt needs each only once.
fn check_contacts(input: &mut Reader<'_>, structure: &Structure) -> Result<(), CodecError> {
    // The body may be gone since the step, so its slot can have a higher number by now.
    let existed = |id: u32| {
        let slot = structure.slots.get((id & SLOT_MASK) as usize);
        slot.is_some_and(|&(last, _)| (1..=u32::from(last)).contains(&(id >> SLOT_BITS)))
    };
    let count: u32 = input.value()?;
    require(count <= MAX_PAIRS, "too many pairs of bodies")?;
    let mut last_pair = None;
    let mut manifolds = 0;
    for _ in 0..count {
        let ([a, b], offset, turn, count): Pair = input.value()?;
        require(
            a < b && existed(a) && existed(b),
            "a contact of bodies that never were",
        )?;
        require(
            // Jolt compares them as one number, with the second body in the high half.
            last_pair.replace([b, a]) < Some([b, a]),
            "pairs of bodies out of order",
        )?;
        require(
            is_reachable(offset) && limits::all_within(&turn, 1.01),
            "a pair of bodies is where no run leads",
        )?;
        let mut last_parts = None;
        for _ in 0..count {
            manifolds += 1;
            require(manifolds <= MAX_CONTACTS, "too many contacts")?;
            // The parts are only names to Jolt here, so any value will do.
            let ([its_a, part_a, its_b, part_b], points, normal, friction): Manifold =
                input.value()?;
            require([its_a, its_b] == [a, b], "a contact of other bodies")?;
            require(
                last_parts.replace([part_a, part_b]) < Some([part_a, part_b]),
                "contacts out of order",
            )?;
            require(
                (1..=MAX_POINTS).contains(&points),
                "a contact with no or too many points",
            )?;
            // Jolt divides by its length.
            require(
                (normal.dot(normal) - 1.0).abs() <= 0.1,
                "the normal of a contact needs length one",
            )?;
            let mut impulses_fit = limits::all_within(&friction, LARGEST_CONTACT_IMPULSE);
            for _ in 0..points {
                let (places, impulse): Point = input.value()?;
                require(
                    limits::all_within(&places, FARTHEST_CONTACT),
                    "a contact is too far away",
                )?;
                impulses_fit &= (0.0..=LARGEST_CONTACT_IMPULSE).contains(&impulse);
            }
            require(impulses_fit, "the impulse of a contact is out of range")?;
        }
    }
    // Only bodies with continuous collision detection have these, and we make none.
    let continuous: u32 = input.value()?;
    require(continuous == 0, "contacts of a kind that we don't use")
}

/// In the order of Jolt's list.
fn check_joints(input: &mut Reader<'_>, structure: &Structure) -> Result<(), CodecError> {
    let count: u32 = input.value()?;
    require(
        count as usize == structure.joints.len(),
        "Jolt has another number of joints",
    )?;
    for expected in 0..count {
        let (place, enabled, impulses, motors, states, velocity, rotation): JointState =
            input.value()?;
        require(place == expected, "joints out of order")?;
        require(
            limits::all_within(&impulses, LARGEST_IMPULSE),
            "the impulse of a joint is out of range",
        )?;
        require(
            enabled
                && motors == [0.0; 3]
                && states == [0; 2]
                && velocity == Vec3::ZERO
                && rotation == Quat::IDENTITY,
            "a joint is off or has a motor",
        )?;
    }
    Ok(())
}

/// What Jolt writes for a character, field by field.
type CharacterState = (
    [u32; 3], // Ground: state, body and part of its shape.
    [f32; 9], // Ground: position, normal and velocity.
    Vec3,     // Position.
    Quat,
    [f32; 4], // Velocity, and the length of the last step.
    bool,     // Whether there were too many hits.
    Vec<ContactState>,
);
type ContactState = (
    [u32; 3],  // Body, character and part of the shape.
    [f32; 14], // Position, velocity, two normals, distance and fraction.
    u8,        // Motion type of the body.
    [bool; 4], // Sensor, touched, discarded, and whether it pushes the character.
);

pub(super) fn check_character(bytes: &[u8]) -> Result<(), CodecError> {
    // The last values of Jolt's enums, whose type in C differs between platforms.
    const IN_AIR: u32 = 3;
    const DYNAMIC: u8 = 2;
    let mut input = Reader::new(bytes);
    let (
        ground,
        [gx, gy, gz, nx, ny, nz, ground_velocity @ ..],
        position,
        rotation,
        last,
        _,
        contacts,
    ): CharacterState = input.value()?;
    let is_normal = |n: &[f32]| limits::all_within(n, 1.01);
    let is_contact = |(_, numbers, motion, [_, touched, _, _]): &ContactState| {
        let (place, normals) = (&numbers[..6], &numbers[6..12]);
        *motion <= DYNAMIC
            // Jolt saves no others.
            && *touched
            && limits::are_reachable(place)
            && is_normal(normals)
            && limits::are_reachable(&numbers[12..])
    };
    let [vx, vy, vz, last_step] = last;
    let fits = ground[0] <= IN_AIR
        && limits::are_reachable(&[gx, gy, gz])
        && is_normal(&[nx, ny, nz])
        && limits::are_reachable(&ground_velocity)
        && is_reachable(position)
        && rotation == Quat::IDENTITY
        && limits::are_reachable(&[vx, vy, vz])
        && last_step == TICK
        && contacts.len() <= MAX_HITS as usize
        && contacts.iter().all(is_contact)
        && input.is_empty();
    fits.then_some(())
        .ok_or_else(|| CodecError::Invalid("not the state of a character".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Body, Joint, Physics, Shape};
    use kepler_ecs::codec::Writer;
    use kepler_ecs::{Part, World};
    use std::collections::BTreeMap;

    /// The size of a static body, a moving one, a pair and a manifold without its points.
    const FIXED: usize = 33;
    const MOVING: usize = FIXED + 101;
    const PAIR: usize = 36;
    const MANIFOLD: usize = 42;

    const BODIES: usize = 17;
    const CONTACTS: usize = BODIES + 4 + FIXED + 2 * MOVING;

    /// A box on a floor, with a ball on a joint that touches nothing.
    fn example() -> (Vec3, Structure, Vec<u8>) {
        let mut entities = World::new();
        let [floor, block, ball] = std::array::from_fn(|_| entities.spawn());
        let mut p = Physics::default();
        let half = Vec3::new(0.5, 0.5, 0.5);
        let shape = Shape::Box { half: half * 10.0 };
        p.add_body(floor, Body::new(shape, Motion::Static, Vec3::Y * -5.0));
        let shape = Shape::Box { half };
        p.add_body(block, Body::new(shape, Motion::Dynamic, Vec3::Y * 0.5));
        let shape = Shape::Sphere { radius: 0.2 };
        p.add_body(ball, Body::new(shape, Motion::Dynamic, Vec3::Y * 3.0));
        p.add_joint(Joint {
            a: block,
            b: ball,
            anchor_a: Vec3::Y * 1.5,
            anchor_b: Vec3::Y * -1.0,
            cone: 0.1,
            twist: [0.0, 0.0],
        });
        (0..3).for_each(|_| p.step(&BTreeMap::new()));
        let mut out = Writer::new();
        p.save(&mut out).unwrap();
        let mut input = Reader::new(out.as_bytes());
        let gravity = input.value().unwrap();
        let structure = input.value().unwrap();
        (gravity, structure, input.bytes().unwrap().to_vec())
    }

    #[test]
    fn each_fault_has_a_name() {
        let (gravity, structure, good) = example();
        assert_eq!(check_system(&good, gravity, &structure), Ok(()));
        let manifold = CONTACTS + 4 + PAIR;
        let points = u16::from_le_bytes([good[manifold + 16], good[manifold + 17]]);
        assert_eq!(points, 4, "the box stands on four corners");
        let joints = manifold + MANIFOLD + 4 * 28 + 4;

        let first = BODIES + 4;
        let block = first + FIXED;
        let floor_id = u32::from_le_bytes(good[first..first + 4].try_into().unwrap());
        let one = 1u32.to_le_bytes();
        let many = u32::MAX.to_le_bytes();
        let huge = 1.0e30f32.to_le_bytes();
        let below = (-1.0f32).to_le_bytes();
        let b = &good[CONTACTS + 8..CONTACTS + 12];
        let faults: [(usize, &[u8], &str); 31] = [
            (0, &[7], "a part of Jolt's state is missing"),
            (1, &huge, "the last step had another length"),
            (9, &huge, "Jolt has another gravity"),
            (BODIES, &many, "Jolt has another number of bodies"),
            (BODIES, &one, "Jolt has another number of bodies"),
            // The same body twice.
            (block, &floor_id.to_le_bytes(), "Jolt has another body"),
            (first + 4, &[1], "a static body is awake"),
            (first + 5, &huge, "a body is where no run leads"),
            (block + 17, &huge, "a body is where no run leads"),
            (block + 33, &huge, "a body is too fast"),
            (block + 57, &one, "a force acts on a body"),
            (block + 81, &huge, "a body can't rest like that"),
            (block + 93, &below, "a body can't rest like that"),
            (block + 129, &below, "a body can't rest like that"),
            (block + 129, &huge, "a body can't rest like that"),
            (block + 133, &[0], "a body can't rest like that"),
            (CONTACTS, &many, "too many pairs of bodies"),
            (CONTACTS + 4, &many, "a contact of bodies that never were"),
            // Slot 0 had no body with sequence 0, and 0 is still the first of the two.
            (CONTACTS + 4, &[0; 4], "a contact of bodies that never were"),
            (CONTACTS + 4, b, "a contact of bodies that never were"),
            (
                CONTACTS + 12,
                &huge,
                "a pair of bodies is where no run leads",
            ),
            (manifold, &one, "a contact of other bodies"),
            (manifold + 16, &[0], "a contact with no or too many points"),
            (manifold + 16, &[5], "a contact with no or too many points"),
            (
                manifold + 18,
                &[0; 12],
                "the normal of a contact needs length one",
            ),
            (
                manifold + 30,
                &huge,
                "the impulse of a contact is out of range",
            ),
            (manifold + 42, &huge, "a contact is too far away"),
            (joints - 4, &one, "contacts of a kind that we don't use"),
            (joints, &many, "Jolt has another number of joints"),
            (joints + 4, &one, "joints out of order"),
            (joints + 8, &[0], "a joint is off or has a motor"),
        ];
        for (at, bytes, fault) in faults {
            let mut bad = good.clone();
            bad[at..at + bytes.len()].copy_from_slice(bytes);
            assert_eq!(
                check_system(&bad, gravity, &structure),
                Err(CodecError::Invalid(fault.into())),
                "byte {at}"
            );
        }
        let longer = [&good[..], &[0]].concat();
        assert!(check_system(&longer, gravity, &structure).is_err());
    }

    /// Jolt's tables don't look for a key that is there already.
    #[test]
    fn a_contact_that_comes_twice_is_an_error() {
        let (gravity, structure, good) = example();
        let pair = CONTACTS + 4..CONTACTS + 4 + PAIR + MANIFOLD + 4 * 28;
        assert_eq!(good[CONTACTS], 1);
        let mut twice = good.clone();
        twice[CONTACTS] = 2;
        twice.splice(pair.end..pair.end, good[pair.clone()].iter().copied());
        assert_eq!(
            check_system(&twice, gravity, &structure),
            Err(CodecError::Invalid("pairs of bodies out of order".into()))
        );
        let mut twice = good.clone();
        twice[pair.start + PAIR - 4] = 2;
        let manifold = good[pair.start + PAIR..pair.end].iter().copied();
        twice.splice(pair.end..pair.end, manifold);
        assert_eq!(
            check_system(&twice, gravity, &structure),
            Err(CodecError::Invalid("contacts out of order".into()))
        );
    }

    /// Jolt keeps contacts in a pool of a fixed size, so more than that must not get in.
    #[test]
    fn more_contacts_than_jolt_holds_are_an_error() {
        let (gravity, structure, good) = example();
        let pair = CONTACTS + 4..CONTACTS + 4 + PAIR;
        let manifold = &good[pair.end..pair.end + MANIFOLD + 4 * 28];
        let mut many = good[..pair.end].to_vec();
        let count = MAX_CONTACTS + 1;
        many[pair.end - 4..pair.end].copy_from_slice(&count.to_le_bytes());
        // The contacts differ in the first part, and go up.
        for part in 0..MAX_CONTACTS {
            let at = many.len();
            many.extend_from_slice(manifold);
            many[at + 4..at + 8].copy_from_slice(&part.to_le_bytes());
        }
        many.extend_from_slice(manifold);
        assert_eq!(
            check_system(&many, gravity, &structure),
            Err(CodecError::Invalid("too many contacts".into()))
        );
        // As many as Jolt holds get in. What fails then is the manifold left over.
        many[pair.end - 4..pair.end].copy_from_slice(&MAX_CONTACTS.to_le_bytes());
        assert_eq!(
            check_system(&many, gravity, &structure),
            Err(CodecError::Invalid(
                "contacts of a kind that we don't use".into()
            ))
        );
    }

    /// A character that stood on a block for a second, and the bytes of its state.
    fn character() -> Vec<u8> {
        let mut entities = World::new();
        let [block, walker] = std::array::from_fn(|_| entities.spawn());
        let mut p = Physics::default();
        let half = Vec3::new(1.0, 0.5, 1.0);
        p.add_body(
            block,
            Body::new(Shape::Box { half }, Motion::Static, Vec3::Y * 4.0),
        );
        p.add_character(walker, Vec3::Y * 5.5);
        (0..60).for_each(|_| p.step(&BTreeMap::new()));
        let mut out = Writer::new();
        p.save(&mut out).unwrap();
        let mut input = Reader::new(out.as_bytes());
        let _: (Vec3, Structure) = input.value().unwrap();
        input.bytes().unwrap();
        input.bytes().unwrap().to_vec()
    }

    #[test]
    fn a_contact_of_a_character_must_fit() {
        /// Where the contacts start, and the size of one.
        const CONTACTS: usize = 97;
        const CONTACT: usize = 73;
        let good = character();
        assert_eq!(check_character(&good), Ok(()));
        let count = u32::from_le_bytes(good[CONTACTS - 4..CONTACTS].try_into().unwrap());
        assert!(count > 0, "it touches the block");
        assert_eq!(good.len(), CONTACTS + count as usize * CONTACT);

        let huge = 1.0e30f32.to_le_bytes();
        let faults: [(usize, &[u8]); 5] = [
            (12, &huge),         // Where.
            (36, &huge),         // A normal.
            (60, &huge),         // Distance.
            (CONTACT - 5, &[3]), // A motion type that Jolt doesn't have.
            (CONTACT - 3, &[0]), // Not touched.
        ];
        for (at, bytes) in faults {
            let mut bad = good.clone();
            let at = CONTACTS + at;
            bad[at..at + bytes.len()].copy_from_slice(bytes);
            assert_eq!(
                check_character(&bad),
                Err(CodecError::Invalid("not the state of a character".into())),
                "byte {at}"
            );
        }
    }
}
