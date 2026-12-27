//! What is where. A query is a function of the poses and shapes alone.
//!
//! Jolt's tree isn't: its bounds are loose after a move, and other ones after a restore. So the tree
//! only gives candidates, and the exact bounds of each decide. Then each one is tested alone. If they
//! shared a collector, as in Jolt's own queries, a hit could change how the next one is tested.

use super::{Physics, create_shape, from_quat, from_vec, get, is_finite, quat, vec};
use crate::limits::{self, LARGEST, SMALLEST};
use crate::{Motion, Shape};
use kepler_ecs::Entity;
use kepler_math::{Quat, Transform, Vec3};
#[allow(clippy::wildcard_imports)] // Every name starts with JPH_.
use oxijolt_sys::*;
use std::ffi::c_void;
use std::ptr::null;

/// Where a ray or a moving shape meets a body or a character.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub entity: Entity,
    /// How far the ray or shape gets, in metres. Zero if it starts inside or touching.
    pub distance: f32,
    /// On the surface that was hit. At distance zero of a ray, where it starts.
    pub point: Vec3,
    /// Points out of that surface, with length one. At distance zero, against the motion.
    pub normal: Vec3,
}

/// Why a query has no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryError {
    /// A number is NaN or infinite.
    NonFinite,
    /// A value makes no sense, or is out of the range that [`limits`] gives.
    Invalid(&'static str),
}

impl std::fmt::Display for QueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NonFinite => f.write_str("a query has a NaN or an infinity"),
            Self::Invalid(why) => write!(f, "a query isn't valid: {why}"),
        }
    }
}

impl std::error::Error for QueryError {}

/// A body or a character.
struct Target {
    entity: Entity,
    shape: *const JPH_Shape,
    at: Transform,
}

/// The shape of a query. It frees itself.
struct Probe {
    shape: *mut JPH_Shape,
    at: JPH_Mat4,
}

impl Probe {
    fn new(shape: &Shape, at: Transform) -> Result<Self, QueryError> {
        if matches!(shape, Shape::Terrain(_)) {
            return Err(QueryError::Invalid("terrain can't be the shape of a query"));
        }
        if !is_finite(&(shape, at)) {
            return Err(QueryError::NonFinite);
        }
        if !shape.has_size(Motion::Static) {
            return Err(QueryError::Invalid("the shape is too small or too large"));
        }
        if !limits::is_rotation(at.rotation) {
            return Err(QueryError::Invalid("a rotation needs length one"));
        }
        check_place(at.position)?;
        // SAFETY: a `Physics` exists, so Jolt is initialised. `drop` destroys the shape.
        let shape = unsafe { create_shape(shape) };
        if shape.is_null() {
            return Err(QueryError::Invalid("Jolt refused the shape"));
        }
        let at = matrix(Transform {
            rotation: at.rotation.normalized(),
            ..at
        });
        Ok(Self { shape, at })
    }

    fn bounds(&self) -> JPH_AABox {
        // SAFETY: the shape is live until `drop`.
        unsafe { bounds(self.shape, self.at) }
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        // SAFETY: created in `new` and freed only here.
        unsafe { JPH_Shape_Destroy(self.shape) }
    }
}

fn check_place(at: Vec3) -> Result<(), QueryError> {
    if limits::within(at, LARGEST) {
        Ok(())
    } else {
        Err(QueryError::Invalid("it starts too far away"))
    }
}

/// The length of a motion, and the direction against it.
fn check_motion(motion: Vec3) -> Result<(f32, Vec3), QueryError> {
    if !motion.is_finite() {
        return Err(QueryError::NonFinite);
    }
    if !limits::within(motion, LARGEST) {
        return Err(QueryError::Invalid("the motion is too long"));
    }
    let length = motion.length();
    match motion.normalized() {
        Some(direction) if length >= SMALLEST => Ok((length, -direction)),
        _ => Err(QueryError::Invalid("the motion is too short")),
    }
}

fn matrix(at: Transform) -> JPH_Mat4 {
    let zero = JPH_Vec4 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 0.0,
    };
    let mut out = JPH_Mat4 { column: [zero; 4] };
    // SAFETY: all pointers are to live locals.
    unsafe {
        JPH_Mat4_RotationTranslation(&raw mut out, &quat(at.rotation), &vec(at.position));
    }
    out
}

/// # Safety
/// The shape is live.
unsafe fn bounds(shape: *const JPH_Shape, mut at: JPH_Mat4) -> JPH_AABox {
    let mut out = JPH_AABox {
        min: vec(Vec3::ZERO),
        max: vec(Vec3::ZERO),
    };
    let mut scale = ONE;
    // SAFETY: the caller's promise, and the others are live locals.
    unsafe { JPH_Shape_GetWorldSpaceBounds(shape, &raw mut at, &raw mut scale, &raw mut out) };
    out
}

const ONE: JPH_Vec3 = JPH_Vec3 {
    x: 1.0,
    y: 1.0,
    z: 1.0,
};

/// What the box covers on its way.
fn swept(b: &JPH_AABox, motion: Vec3) -> JPH_AABox {
    let each = |pick: fn(f32, f32) -> f32, a: JPH_Vec3| JPH_Vec3 {
        x: pick(a.x, a.x + motion.x),
        y: pick(a.y, a.y + motion.y),
        z: pick(a.z, a.z + motion.z),
    };
    JPH_AABox {
        min: each(kepler_math::f32::min, b.min),
        max: each(kepler_math::f32::max, b.max),
    }
}

fn overlap(a: &JPH_AABox, b: &JPH_AABox) -> bool {
    a.min.x <= b.max.x
        && a.min.y <= b.max.y
        && a.min.z <= b.max.z
        && b.min.x <= a.max.x
        && b.min.y <= a.max.y
        && b.min.z <= a.max.z
}

/// Nearest first, and at the same distance the lowest entity.
fn sorted(mut hits: Vec<Hit>) -> Vec<Hit> {
    hits.sort_by(|a, b| {
        let by_distance = a.distance.total_cmp(&b.distance);
        by_distance.then(a.entity.cmp(&b.entity))
    });
    hits
}

/// These see bodies and characters where they are now, also what was added since the last step.
///
/// They return everything they find: whoever asks is often in there too. The order depends on nothing
/// but the state. Terrain is a surface, hit from both sides, with nothing inside.
impl Physics {
    /// What is on the way from a point, nearest first. At the same distance, the lowest entity is
    /// first. Each entity is there once.
    ///
    /// # Errors
    /// If a number is NaN, infinite or beyond [`limits::LARGEST`], or the motion is shorter than
    /// [`limits::SMALLEST`].
    pub fn cast_ray(&self, from: Vec3, motion: Vec3) -> Result<Vec<Hit>, QueryError> {
        let (length, back) = check_motion(motion)?;
        if !from.is_finite() {
            return Err(QueryError::NonFinite);
        }
        check_place(from)?;
        let start = JPH_AABox {
            min: vec(from),
            max: vec(from),
        };
        let hit = |target: Target| {
            let to_local = target.at.inverse();
            let origin = to_local.apply(from);
            let direction = to_local.rotation.rotate(motion);
            let mut hit = JPH_RayCastResult {
                bodyID: 0,
                fraction: 0.0,
                subShapeID2: 0,
            };
            // SAFETY: the shape is live, and the others are live locals.
            let found = unsafe {
                JPH_Shape_CastRay(target.shape, &vec(origin), &vec(direction), &raw mut hit)
            };
            if !found {
                return None;
            }
            let mut surface = vec(origin + direction * hit.fraction);
            // SAFETY: as above, and Jolt just gave the part of the shape.
            let normal = get(|n| unsafe {
                JPH_Shape_GetSurfaceNormal(target.shape, hit.subShapeID2, &raw mut surface, n);
            });
            let normal = target.at.rotation.rotate(normal);
            // The back of terrain.
            let normal = if normal.dot(back) < 0.0 {
                -normal
            } else {
                normal
            };
            let point = from + motion * hit.fraction;
            Some(new_hit(
                target.entity,
                hit.fraction,
                length,
                point,
                normal,
                back,
            ))
        };
        let near = self.near(&swept(&start, motion));
        Ok(sorted(near.into_iter().filter_map(hit).collect()))
    }

    /// What a shape meets when it moves without turning, in the order of
    /// [`cast_ray`](Self::cast_ray).
    ///
    /// # Errors
    /// Those of [`cast_ray`](Self::cast_ray), and if the shape is terrain, its size is out of the
    /// range that [`limits`] gives, or the rotation isn't of length one.
    pub fn cast_shape(
        &self,
        shape: &Shape,
        from: Transform,
        motion: Vec3,
    ) -> Result<Vec<Hit>, QueryError> {
        unsafe extern "C" fn keep_nearest(
            out: *mut c_void,
            hit: *const JPH_ShapeCastResult,
        ) -> f32 {
            // SAFETY: `out` is the local below, and Jolt passes a live result.
            let (nearest, hit) = unsafe { (&mut *out.cast::<Option<JPH_ShapeCastResult>>(), *hit) };
            let nearest = match nearest {
                Some(nearest) if nearest.fraction <= hit.fraction => nearest,
                _ => nearest.insert(hit),
            };
            // Jolt looks for nothing further than this. The lowest number ends the search.
            if nearest.fraction > 0.0 {
                nearest.fraction
            } else {
                f32::MIN
            }
        }
        let (length, back) = check_motion(motion)?;
        let probe = Probe::new(shape, from)?;
        // SAFETY: zero is valid for every field before `Init` sets it.
        let settings = unsafe {
            let mut s: JPH_ShapeCastSettings = std::mem::zeroed();
            JPH_ShapeCastSettings_Init(&raw mut s);
            // Otherwise it misses what it starts in and moves out of.
            s.backFaceModeConvex = JPH_BackFaceMode_CollideWithBackFaces;
            s.backFaceModeTriangles = JPH_BackFaceMode_CollideWithBackFaces;
            s
        };
        let hit = |target: Target| {
            let mut nearest: Option<JPH_ShapeCastResult> = None;
            // SAFETY: the shapes and the filter are live, and the others are live locals.
            unsafe {
                JPH_CollisionDispatch_CastShapeVsShapeWorldSpace(
                    &vec(motion),
                    probe.shape,
                    target.shape,
                    &ONE,
                    &ONE,
                    &raw const probe.at,
                    &matrix(target.at),
                    &raw const settings,
                    Some(keep_nearest),
                    (&raw mut nearest).cast(),
                    self.shapes,
                );
            }
            let hit = nearest?;
            let point = from_vec(hit.contactPointOn2);
            let normal = -from_vec(hit.penetrationAxis);
            Some(new_hit(
                target.entity,
                hit.fraction,
                length,
                point,
                normal,
                back,
            ))
        };
        let near = self.near(&swept(&probe.bounds(), motion));
        Ok(sorted(near.into_iter().filter_map(hit).collect()))
    }

    /// Everything that a shape touches, the lowest entity first.
    ///
    /// # Errors
    /// If a number is NaN, infinite or out of the range that [`limits`] gives, the shape is terrain,
    /// or the rotation isn't of length one.
    pub fn overlap(&self, shape: &Shape, at: Transform) -> Result<Vec<Entity>, QueryError> {
        unsafe extern "C" fn stop(_: *mut c_void, _: *const JPH_CollideShapeResult) -> f32 {
            f32::MIN
        }
        let probe = Probe::new(shape, at)?;
        // SAFETY: zero is valid for every field before `Init` sets it.
        let settings = unsafe {
            let mut s: JPH_CollideShapeSettings = std::mem::zeroed();
            JPH_CollideShapeSettings_Init(&raw mut s);
            s.backFaceMode = JPH_BackFaceMode_CollideWithBackFaces;
            s
        };
        let touches = |target: &Target| {
            // SAFETY: the shapes and the filter are live, and the others are live locals.
            unsafe {
                JPH_CollisionDispatch_CollideShapeVsShape(
                    probe.shape,
                    target.shape,
                    &ONE,
                    &ONE,
                    &raw const probe.at,
                    &matrix(target.at),
                    &raw const settings,
                    Some(stop),
                    std::ptr::null_mut(),
                    self.shapes,
                )
            }
        };
        let near = self.near(&probe.bounds());
        let mut found: Vec<Entity> = near
            .iter()
            .filter(|t| touches(t))
            .map(|t| t.entity)
            .collect();
        found.sort();
        Ok(found)
    }

    /// The bodies that Jolt's tree has there. Its bounds contain the exact ones, so it misses none, but
    /// it can give more.
    fn in_tree(&self, area: &JPH_AABox) -> Vec<u32> {
        unsafe extern "C" fn collect(out: *mut c_void, id: JPH_BodyID) -> f32 {
            // SAFETY: `out` is the local below.
            unsafe { (*out.cast::<Vec<u32>>()).push(id) };
            f32::MAX // Go on.
        }
        let mut ids: Vec<u32> = Vec::new();
        // SAFETY: the system is live. Null filters accept everything.
        unsafe {
            JPH_BroadPhaseQuery_CollideAABox(
                JPH_PhysicsSystem_GetBroadPhaseQuery(self.system),
                area,
                Some(collect),
                (&raw mut ids).cast(),
                null(),
                null(),
            );
        }
        ids
    }

    /// Everything whose exact bounds overlap the area, in no fixed order.
    fn near(&self, area: &JPH_AABox) -> Vec<Target> {
        let mut ids = self.in_tree(area);
        ids.retain(|&id| overlap(area, &self.bounds(id)));
        let bodies = ids.into_iter().map(|id| {
            let mut rotation = quat(Quat::IDENTITY);
            // SAFETY: only live bodies are in the tree.
            unsafe {
                let body = JPH_PhysicsSystem_GetBodyPtr(self.system, id).cast_mut();
                JPH_Body_GetRotation(body, &raw mut rotation);
                Target {
                    entity: Entity::from_bits(JPH_Body_GetUserData(body)),
                    shape: JPH_Body_GetShape(body),
                    at: Transform {
                        position: get(|v| JPH_Body_GetPosition(body, v)),
                        rotation: from_quat(rotation),
                    },
                }
            }
        });
        // Jolt's tree doesn't have the characters.
        let characters = self.characters.iter().filter_map(|(&entity, &c)| {
            // SAFETY: the character is live, and so is its shape.
            unsafe {
                let target = Target {
                    entity,
                    shape: JPH_CharacterBase_GetShape(c.cast()),
                    at: Transform {
                        position: get(|v| JPH_CharacterVirtual_GetPosition(c, v)),
                        rotation: Quat::IDENTITY,
                    },
                };
                overlap(area, &bounds(target.shape, matrix(target.at))).then_some(target)
            }
        });
        bodies.chain(characters).collect()
    }
}

fn new_hit(
    entity: Entity,
    fraction: f32,
    length: f32,
    point: Vec3,
    normal: Vec3,
    back: Vec3,
) -> Hit {
    let inside = fraction <= 0.0;
    Hit {
        entity,
        // Jolt also takes what is a rounding error past the end.
        distance: kepler_math::f32::clamp(fraction, 0.0, 1.0) * length,
        point,
        normal: if inside {
            back
        } else {
            normal.normalized().unwrap_or(back)
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Body;
    use std::collections::BTreeMap;

    /// Bounds in the tree stay as large as the way of a body, until Jolt builds that part again.
    #[test]
    fn loose_bounds_in_the_tree_give_no_candidates() {
        let mut entities = kepler_ecs::World::new();
        let mut p = Physics::default();
        for i in 0..60u8 {
            let at = Vec3::new(f32::from(i % 10) * 2.0, f32::from(i), 0.0);
            let mut body = Body::new(Shape::Sphere { radius: 0.5 }, Motion::Dynamic, at);
            body.linear = Vec3::new(50.0, f32::from(i) - 30.0, 80.0);
            p.add_body(entities.spawn(), body);
        }
        let mut loose = 0;
        for tick in 0..40u8 {
            p.step(&BTreeMap::new());
            for i in 0..20u8 {
                let corner = Vec3::new(f32::from(i) * 3.0, f32::from(i), f32::from(tick));
                let area = JPH_AABox {
                    min: vec(corner),
                    max: vec(corner + Vec3::new(4.0, 4.0, 4.0)),
                };
                let mut found: Vec<Entity> = p.near(&area).iter().map(|t| t.entity).collect();
                found.sort();
                let bodies = p.structure.bodies.iter();
                let exact: Vec<Entity> = bodies
                    .filter(|(_, (id, _))| overlap(&area, &p.bounds(*id)))
                    .map(|(&e, _)| e)
                    .collect();
                assert_eq!(found, exact, "tick {tick}, area {i}");
                loose += p.in_tree(&area).len() - exact.len();
            }
        }
        assert!(
            loose > 0,
            "the tree had exact bounds, so this tested nothing"
        );
    }
}
