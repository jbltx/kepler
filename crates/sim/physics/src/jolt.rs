mod query;
mod state;

pub use query::{Hit, QueryError};

use crate::limits::{self, FASTEST, FASTEST_BODY, FASTEST_SPIN, LARGEST, LARGEST_IMPULSE};
use crate::{Body, Ground, Joint, JointId, Motion, Shape, TICK};
use kepler_ecs::codec::{CodecError, Reader, Writer};
use kepler_ecs::{Entity, Part};
use kepler_math::{Quat, Transform, Vec3};
#[allow(clippy::wildcard_imports)] // Every name starts with JPH_.
use oxijolt_sys::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, MutexGuard, Once, PoisonError};

/// Why a body can't be set so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetError {
    /// The entity has no body. A character doesn't count.
    NoBody,
    /// A number is NaN or infinite.
    NonFinite,
    /// A value makes no sense, or is out of the range that [`limits`] gives.
    Invalid(&'static str),
}

impl std::fmt::Display for SetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoBody => f.write_str("the entity has no body"),
            Self::NonFinite => f.write_str("a NaN or an infinity"),
            Self::Invalid(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for SetError {}

const MAX_BODIES: usize = limits::MOST_BODIES;
const MAX_PAIRS: u32 = 65536;
const MAX_CONTACTS: u32 = 16384;
const WORK_MEMORY: u32 = 32 << 20;
/// Of a character in one step.
const MAX_HITS: u32 = 256;

/// Object layers, and broad phase layers with the same numbers.
const FIXED: u32 = 0;
const MOVING: u32 = 1;

/// Jolt's `BodyID`: 23 bits of slot, 8 bits of sequence.
const SLOT_BITS: u32 = 23;
const SLOT_MASK: u32 = (1 << SLOT_BITS) - 1;

const CHARACTER_HALF: f32 = 0.5;
const CHARACTER_RADIUS: f32 = 0.35;
const CHARACTER_MASS: f32 = 80.0;
const STEP_HEIGHT: f32 = 0.4;

/// Which objects exist, and in what order Jolt holds them. Jolt's state stream has neither.
#[derive(Default, Serialize, Deserialize)]
struct Structure {
    bodies: BTreeMap<Entity, (u32, Body)>,
    /// In the order of Jolt's constraint list, which its state stream relies on.
    joints: Vec<(JointId, Joint)>,
    /// Never reused, because Jolt orders by them.
    next_joint: u32,
    next_character: u32,
    characters: BTreeMap<Entity, (u32, Vec3)>,
    /// Per slot, the last sequence number and whether a body lives there. A free slot at the last
    /// number waits for the next step: until then Jolt remembers ids of the last one, in its
    /// contacts and those of characters, and would take a new body with such an id for the old.
    slots: Vec<(u8, bool)>,
}

impl Structure {
    fn joint_fault(&self, joint: &Joint) -> Option<&'static str> {
        match (self.bodies.get(&joint.a), self.bodies.get(&joint.b)) {
            (Some((_, a)), Some((_, b))) => joint.fault(a, b),
            _ => Some("a joint needs two bodies"),
        }
    }

    /// Bytes can hold anything, and Jolt trusts what it gets.
    fn is_valid(&self) -> bool {
        let bodies = self.bodies.values().all(|(id, body)| {
            let slot = self.slots.get((id & SLOT_MASK) as usize);
            body.fault().is_none()
                && slot.is_some_and(|&(sequence, used)| {
                    used && *id == body_id(sequence, id & SLOT_MASK)
                })
        });
        let joints = self
            .joints
            .iter()
            .all(|(id, j)| id.0 < self.next_joint && self.joint_fault(j).is_none());
        let characters = self.characters.iter().all(|(e, (id, start))| {
            *id < self.next_character
                && limits::within(*start, LARGEST)
                && !self.bodies.contains_key(e)
        });
        bodies
            && joints
            && characters
            && self.slots.len() <= MAX_BODIES
            && self.bodies.len() == self.slots.iter().filter(|s| s.1).count()
            && all_differ(self.bodies.values().map(|b| b.0))
            && all_differ(self.joints.iter().map(|j| j.0.0))
            && all_differ(self.characters.values().map(|c| c.0))
    }
}

fn all_differ(mut ids: impl Iterator<Item = u32>) -> bool {
    let mut seen = BTreeSet::new();
    ids.all(|id| seen.insert(id))
}

fn body_id(sequence: u8, slot: u32) -> u32 {
    u32::from(sequence) << SLOT_BITS | slot
}

/// Hold this to create or destroy a Jolt system: joltc keeps all of them in one map of the process,
/// without a lock. Nothing in a tick uses that map.
fn lock_systems() -> MutexGuard<'static, ()> {
    static SYSTEMS: Mutex<()> = Mutex::new(());
    // It guards no data of ours, so a panic elsewhere leaves nothing broken.
    SYSTEMS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn is_finite(value: &impl Serialize) -> bool {
    Writer::checking().value(value) != Err(CodecError::NonFinite)
}

/// What [`Physics::write_body`] puts in a body.
enum Write {
    /// A pose, with how to wake.
    Pose(Transform, JPH_Activation),
    /// A linear velocity, which wakes.
    Linear(Vec3),
    /// An angular velocity, which wakes.
    Angular(Vec3),
}

/// The rigid body world. One entity has at most one body or character.
///
/// No call takes a NaN or an infinity, and none panics because of one. The call puts a harmless
/// finite value in its place, and [`step`](Self::step) does nothing from then on. Every check and
/// save fails until the next load, so a [`Schedule`](kepler_ecs::Schedule) names the system.
/// Finite values that make no sense, or are out of the range that [`limits`] gives, panic at the
/// call, before anything changes.
///
/// A step with more contacts than Jolt has room for also stops steps and saves until the next
/// load, see [`step`](Self::step).
pub struct Physics {
    system: *mut JPH_PhysicsSystem,
    bodies: *mut JPH_BodyInterface,
    jobs: *mut JPH_JobSystem,
    memory: *mut JPH_TempAllocator,
    /// Accepts everything. Queries write to their filter, and without one all worlds share one.
    shapes: *mut JPH_ShapeFilter,
    joints: BTreeMap<JointId, *mut JPH_Constraint>,
    characters: BTreeMap<Entity, *mut JPH_CharacterVirtual>,
    structure: Structure,
    gravity: Vec3,
    touched: bool,
    /// A call got a NaN or an infinity. Not state: nothing can be saved while it is set.
    refused: bool,
    /// A step had more contacts than Jolt has room for. Not state, like `refused`.
    crowded: bool,
}

// SAFETY: Jolt objects aren't tied to a thread. `Physics` owns all of its own and shares none, so it
// can move. It is not `Sync`.
unsafe impl Send for Physics {}

fn vec(v: Vec3) -> JPH_Vec3 {
    JPH_Vec3 {
        x: v.x,
        y: v.y,
        z: v.z,
    }
}
fn from_vec(v: JPH_Vec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}
fn quat(q: Quat) -> JPH_Quat {
    JPH_Quat {
        x: q.x,
        y: q.y,
        z: q.z,
        w: q.w,
    }
}
fn from_quat(q: JPH_Quat) -> Quat {
    Quat {
        x: q.x,
        y: q.y,
        z: q.z,
        w: q.w,
    }
}

/// Calls a getter that fills a vector.
fn get(fill: impl FnOnce(*mut JPH_Vec3)) -> Vec3 {
    let mut out = vec(Vec3::ZERO);
    fill(&mut out);
    from_vec(out)
}

/// A state stream that frees itself.
struct Recorder(*mut JPH_StateRecorder);

impl Recorder {
    fn new() -> Self {
        // SAFETY: a `Physics` exists, so Jolt is initialised.
        Self(unsafe { JPH_StateRecorder_Create() })
    }

    fn playing(bytes: &[u8]) -> Self {
        let r = Self::new();
        // SAFETY: the stream is live and copies the bytes.
        unsafe {
            JPH_StateRecorder_WriteBytes(r.0, bytes.as_ptr().cast(), bytes.len());
            JPH_StateRecorder_Rewind(r.0);
        }
        r
    }

    fn bytes(&self) -> Vec<u8> {
        // SAFETY: the stream is live and the buffer has the size it reports.
        unsafe {
            let mut out = vec![0; JPH_StateRecorder_GetDataSize(self.0)];
            JPH_StateRecorder_CopyData(self.0, out.as_mut_ptr().cast(), out.len());
            out
        }
    }

    fn failed(&self) -> bool {
        // SAFETY: the stream is live.
        unsafe { JPH_StateRecorder_IsFailed(self.0) }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        // SAFETY: created in `new` and freed only here.
        unsafe { JPH_StateRecorder_Destroy(self.0) }
    }
}

impl Default for Physics {
    fn default() -> Self {
        Self::new(Vec3::new(0.0, -9.81, 0.0))
    }
}

impl Physics {
    /// The name to add it to a world with.
    pub const NAME: &str = "kepler.physics";

    /// # Panics
    /// If gravity is finite but not along Y or too strong, or Jolt can't start.
    #[must_use]
    pub fn new(gravity: Vec3) -> Self {
        let refused = !is_finite(&gravity);
        let gravity = if refused { Vec3::ZERO } else { gravity };
        assert!(
            limits::is_gravity(gravity),
            "gravity must be along Y and at most {} m/s²",
            limits::STRONGEST_GRAVITY
        );
        static START: Once = Once::new();
        // SAFETY: once per process, before anything else in Jolt.
        START.call_once(|| assert!(unsafe { JPH_Init() }, "Jolt can't start"));
        // SAFETY: Jolt is initialised. The system takes over the three layer tables. Zero is a
        // valid value for every field of the settings.
        unsafe {
            let pairs = JPH_ObjectLayerPairFilterTable_Create(2);
            JPH_ObjectLayerPairFilterTable_EnableCollision(pairs, FIXED, MOVING);
            JPH_ObjectLayerPairFilterTable_EnableCollision(pairs, MOVING, MOVING);
            let layers = JPH_BroadPhaseLayerInterfaceTable_Create(2, 2);
            JPH_BroadPhaseLayerInterfaceTable_MapObjectToBroadPhaseLayer(layers, FIXED, 0);
            JPH_BroadPhaseLayerInterfaceTable_MapObjectToBroadPhaseLayer(layers, MOVING, 1);
            let mut settings: JPH_PhysicsSystemSettings = std::mem::zeroed();
            settings.maxBodies = u32::try_from(MAX_BODIES).expect("a small constant");
            settings.maxBodyPairs = MAX_PAIRS;
            settings.maxContactConstraints = MAX_CONTACTS;
            settings.broadPhaseLayerInterface = layers;
            settings.objectLayerPairFilter = pairs;
            settings.objectVsBroadPhaseLayerFilter =
                JPH_ObjectVsBroadPhaseLayerFilterTable_Create(layers, 2, pairs, 2);
            let system = {
                let _lock = lock_systems();
                JPH_PhysicsSystem_Create(&raw const settings)
            };
            JPH_PhysicsSystem_SetGravity(system, &vec(gravity));
            Self {
                system,
                bodies: JPH_PhysicsSystem_GetBodyInterface(system),
                jobs: JPH_JobSystemSingleThreaded_Create(0),
                memory: JPH_TempAllocator_Create(WORK_MEMORY),
                shapes: JPH_ShapeFilter_Create(null_mut()),
                joints: BTreeMap::new(),
                characters: BTreeMap::new(),
                structure: Structure::default(),
                gravity,
                touched: true,
                refused,
                crowded: false,
            }
        }
    }

    /// `value`, or `other` if there is a NaN or an infinity in it. The next check reports that.
    fn finite_or<T: Serialize>(&mut self, value: T, other: impl FnOnce(&T) -> T) -> T {
        if is_finite(&value) {
            return value;
        }
        (self.touched, self.refused) = (true, true);
        other(&value)
    }

    /// # Panics
    /// If the entity already has a body or a character, a dynamic body has a terrain shape, the
    /// rotation isn't of length one, a value is out of the range that [`limits`] gives, or there
    /// are too many bodies.
    pub fn add_body(&mut self, entity: Entity, body: Body) {
        self.assert_unused(entity);
        let slots = &self.structure.slots;
        let slot = slots.iter().position(|&s| !s.1 && s.0 < u8::MAX);
        let slot = slot.unwrap_or(slots.len());
        assert!(slot < MAX_BODIES, "more than {MAX_BODIES} bodies");
        let sequence = slots.get(slot).map_or(0, |s| s.0) + 1;
        let body = self.finite_or(body, |body| {
            Body::new(Shape::Sphere { radius: 0.5 }, body.motion, Vec3::ZERO)
        });
        if let Some(fault) = body.fault() {
            panic!("entity {entity}: {fault}");
        }
        self.touched = true;
        let id = body_id(sequence, u32::try_from(slot).expect("checked above"));
        self.create_body(entity, id, &body);
        if slot == self.structure.slots.len() {
            self.structure.slots.push((sequence, true));
        } else {
            self.structure.slots[slot] = (sequence, true);
        }
        self.structure.bodies.insert(entity, (id, body));
    }

    /// Also removes the joints attached to it, and wakes what touched it. `false` if the entity has
    /// no body.
    pub fn remove_body(&mut self, entity: Entity) -> bool {
        let Some(&(id, _)) = self.structure.bodies.get(&entity) else {
            return false;
        };
        self.touched = true;
        let attached = |j: &(JointId, Joint)| j.1.a == entity || j.1.b == entity;
        while let Some(at) = self.structure.joints.iter().position(attached) {
            self.remove_joint_at(at);
        }
        let bounds = self.bounds(id);
        self.structure.bodies.remove(&entity);
        self.structure.slots[(id & SLOT_MASK) as usize].1 = false;
        // SAFETY: the body is live, and no joint refers to it any more.
        unsafe { JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, id) };
        self.wake_near(&bounds);
        true
    }

    fn bounds(&self, id: u32) -> JPH_AABox {
        let mut out = JPH_AABox {
            min: vec(Vec3::ZERO),
            max: vec(Vec3::ZERO),
        };
        // SAFETY: the callers pass the id of a live body.
        unsafe {
            JPH_Body_GetWorldSpaceBounds(
                JPH_PhysicsSystem_GetBodyPtr(self.system, id),
                &raw mut out,
            );
        }
        out
    }

    /// Jolt lets a sleeping body hang in the air when its support goes. This looks at every body
    /// instead of asking Jolt's broad phase, whose bounds are loose and differ after a restore.
    fn wake_near(&self, gone: &JPH_AABox) {
        const MARGIN: f32 = 0.05;
        let apart = |a: &JPH_AABox, b: &JPH_AABox| {
            a.min.x - MARGIN > b.max.x || a.min.y - MARGIN > b.max.y || a.min.z - MARGIN > b.max.z
        };
        for (id, body) in self.structure.bodies.values() {
            let bounds = self.bounds(*id);
            if body.motion == Motion::Dynamic && !apart(gone, &bounds) && !apart(&bounds, gone) {
                // SAFETY: the body is live.
                unsafe { JPH_BodyInterface_ActivateBody(self.bodies, *id) };
            }
        }
    }

    /// # Panics
    /// If one of the two entities has no body, they are the same, the limits are out of order or
    /// beyond half a turn, or an anchor is further out than [`limits`] allows.
    pub fn add_joint(&mut self, joint: Joint) -> JointId {
        for e in [joint.a, joint.b] {
            assert!(
                self.structure.bodies.contains_key(&e),
                "entity {e} has no body"
            );
        }
        assert!(joint.a != joint.b, "a joint needs two bodies");
        let stand_in = Joint {
            a: joint.a,
            b: joint.b,
            anchor_a: Vec3::ZERO,
            anchor_b: Vec3::ZERO,
            cone: 0.0,
            twist: [0.0, 0.0],
        };
        let joint = self.finite_or(joint, |_| stand_in.clone());
        // The bodies may be stand-ins too, and too small for the anchors.
        let joint = if self.refused { stand_in } else { joint };
        if let Some(fault) = self.structure.joint_fault(&joint) {
            panic!("{fault}");
        }
        self.touched = true;
        let id = JointId(self.structure.next_joint);
        self.structure.next_joint += 1;
        self.create_joint(id, &joint);
        self.structure.joints.push((id, joint));
        id
    }

    /// Wakes both bodies. `false` if the joint is gone already.
    pub fn remove_joint(&mut self, id: JointId) -> bool {
        let at = self.structure.joints.iter().position(|j| j.0 == id);
        at.map(|at| self.remove_joint_at(at)).is_some()
    }

    fn remove_joint_at(&mut self, at: usize) {
        self.touched = true;
        // Jolt also moves the last constraint into the gap.
        let (id, joint) = self.structure.joints.swap_remove(at);
        self.destroy_joint(id);
        for (id, body) in [&joint.a, &joint.b].map(|e| &self.structure.bodies[e]) {
            if body.motion == Motion::Dynamic {
                // SAFETY: the body is live: joints go before their bodies.
                unsafe { JPH_BodyInterface_ActivateBody(self.bodies, *id) };
            }
        }
    }

    /// Adds a walking capsule, 1.7 m tall. It isn't a body: it moves when [`step`](Self::step) gets
    /// an input for it, pushes bodies, and other characters pass through it.
    ///
    /// # Panics
    /// If the entity already has a body or a character, or the position is beyond [`limits::LARGEST`].
    pub fn add_character(&mut self, entity: Entity, position: Vec3) {
        self.assert_unused(entity);
        let position = self.finite_or(position, |_| Vec3::ZERO);
        assert!(
            limits::within(position, LARGEST),
            "entity {entity}: a character is too far away"
        );
        self.touched = true;
        let id = self.structure.next_character;
        self.structure.next_character += 1;
        self.create_character(entity, id, position);
        self.structure.characters.insert(entity, (id, position));
    }

    /// `false` if the entity has no character.
    pub fn remove_character(&mut self, entity: Entity) -> bool {
        let Some(character) = self.characters.remove(&entity) else {
            return false;
        };
        self.touched = true;
        self.structure.characters.remove(&entity);
        // SAFETY: the character was live and nothing else refers to it.
        unsafe { JPH_CharacterBase_Destroy(character.cast()) };
        true
    }

    fn assert_unused(&self, entity: Entity) {
        let s = &self.structure;
        assert!(
            !s.bodies.contains_key(&entity) && !s.characters.contains_key(&entity),
            "entity {entity} already has a body or a character"
        );
    }

    /// Moves everything one tick. `walk` gives characters a horizontal velocity, in metres per
    /// second along X and Z. A character without an entry stands still. The order of entries
    /// doesn't matter. Nothing moves if any entry has a NaN or an infinity.
    ///
    /// If there are more contacts than Jolt has room for, Jolt drops some and finishes the step. The
    /// world is then refused: steps do nothing, and every check and save fails until the next load.
    /// So a [`Schedule`](kepler_ecs::Schedule) stops at the system that stepped, with an error for
    /// [`Physics::NAME`].
    ///
    /// # Panics
    /// If an entry is beyond [`limits::FASTEST`].
    pub fn step(&mut self, walk: &BTreeMap<Entity, [f32; 2]>) {
        self.touched = true;
        self.refused |= !walk.values().flatten().all(|v| v.is_finite());
        if self.refused || self.crowded {
            return;
        }
        for (entity, speed) in walk {
            assert!(
                limits::all_within(speed, FASTEST),
                "entity {entity}: {speed:?} is too fast"
            );
        }
        // SAFETY: all objects are live and belong to this system. Null filters accept everything.
        unsafe {
            let settings = JPH_ExtendedUpdateSettings {
                stickToFloorStepDown: vec(Vec3::Y * -0.5),
                walkStairsStepUp: vec(Vec3::Y * STEP_HEIGHT),
                walkStairsMinStepForward: 0.02,
                walkStairsStepForwardTest: 0.15,
                // cos 75 degrees, Jolt's default.
                walkStairsCosAngleForwardContact: 0.258_819_04,
                walkStairsStepDownExtra: vec(Vec3::ZERO),
            };
            let gravity = vec(self.gravity);
            for (entity, &c) in &self.characters {
                let [x, z] = walk.get(entity).copied().unwrap_or_default();
                if self.touched_a_removed_body(c) {
                    JPH_CharacterVirtual_RefreshContacts2(
                        c,
                        null(),
                        null(),
                        null(),
                        self.shapes,
                        self.memory,
                    );
                }
                JPH_CharacterVirtual_UpdateGroundVelocity(c);
                let next = if JPH_CharacterBase_GetGroundState(c.cast()) == JPH_GroundState_OnGround
                {
                    get(|v| JPH_CharacterBase_GetGroundVelocity(c.cast(), v)) + Vec3::new(x, 0.0, z)
                } else {
                    let now = get(|v| JPH_CharacterVirtual_GetLinearVelocity(c, v));
                    Vec3::new(x, now.y + self.gravity.y * TICK, z)
                };
                // Jolt limits the speed of bodies, but not of characters.
                let limited = |v| kepler_math::f32::clamp(v, -FASTEST, FASTEST);
                let next = Vec3::new(limited(next.x), limited(next.y), limited(next.z));
                JPH_CharacterVirtual_SetLinearVelocity(c, &vec(next));
                JPH_CharacterVirtual_ExtendedUpdate2(
                    c,
                    TICK,
                    &raw const gravity,
                    &raw const settings,
                    null(),
                    null(),
                    null(),
                    self.shapes,
                    self.memory,
                );
            }
            let error = JPH_PhysicsSystem_Update2(self.system, TICK, 1, self.memory, self.jobs);
            // Which contacts Jolt drops depends on its order, so the result is deterministic but
            // wrong. Nothing may save it.
            self.crowded = error != JPH_PhysicsUpdateError_None;
        }
        self.calm_joints();
        // Now nothing remembers the bodies that were gone before this step.
        for slot in &mut self.structure.slots {
            if *slot == (u8::MAX, false) {
                slot.0 = 0;
            }
        }
    }

    /// Jolt starts a step from the impulses of the last one. If a joint can't be satisfied, for
    /// example because its bodies start far apart, they grow every step until they overflow. So a
    /// joint far beyond any real load starts from zero.
    fn calm_joints(&mut self) {
        for &joint in self.joints.values() {
            // SAFETY: the joint is live, and all of ours are of this type.
            unsafe {
                let swing_twist = joint.cast();
                let impulse =
                    get(|v| JPH_SwingTwistConstraint_GetTotalLambdaPosition(swing_twist, v));
                let turning = Vec3::new(
                    JPH_SwingTwistConstraint_GetTotalLambdaTwist(swing_twist),
                    JPH_SwingTwistConstraint_GetTotalLambdaSwingY(swing_twist),
                    JPH_SwingTwistConstraint_GetTotalLambdaSwingZ(swing_twist),
                );
                if !limits::within(impulse, LARGEST_IMPULSE)
                    || !limits::within(turning, LARGEST_IMPULSE)
                {
                    JPH_Constraint_ResetWarmStart(joint);
                }
            }
        }
    }

    /// Jolt keeps the contacts of the last step, and with them the ground, when their body goes.
    fn touched_a_removed_body(&self, c: *mut JPH_CharacterVirtual) -> bool {
        // SAFETY: the callers pass a live character, the index is in range, and zero is valid for
        // every field.
        let contact = |i| unsafe {
            let mut out: JPH_CharacterContact = std::mem::zeroed();
            JPH_CharacterVirtual_GetActiveContact(c, i, &raw mut out);
            out
        };
        // SAFETY: as above.
        let count = unsafe { JPH_CharacterVirtual_GetNumActiveContacts(c) };
        (0..count).map(contact).any(|contact| {
            let slot = contact.bodyB & SLOT_MASK;
            let live = self.structure.slots.get(slot as usize);
            // A snapshot has only contacts with a collision, so the others must not count.
            contact.hadCollision
                && !live.is_some_and(|&(sequence, used)| {
                    used && contact.bodyB == body_id(sequence, slot)
                })
        })
    }

    /// Where the body or character of an entity is.
    #[must_use]
    pub fn transform(&self, entity: Entity) -> Option<Transform> {
        if let Some(&c) = self.characters.get(&entity) {
            // SAFETY: the character is live.
            let position = get(|v| unsafe { JPH_CharacterVirtual_GetPosition(c, v) });
            return Some(Transform {
                position,
                rotation: Quat::IDENTITY,
            });
        }
        let id = self.structure.bodies.get(&entity)?.0;
        let (mut p, mut q) = (vec(Vec3::ZERO), quat(Quat::IDENTITY));
        // SAFETY: the body is live, and the pointers are to locals.
        unsafe {
            JPH_BodyInterface_GetPosition(self.bodies, id, &raw mut p);
            JPH_BodyInterface_GetRotation(self.bodies, id, &raw mut q);
        }
        Some(Transform {
            position: from_vec(p),
            rotation: from_quat(q),
        })
    }

    /// Linear velocity in metres per second.
    #[must_use]
    pub fn velocity(&self, entity: Entity) -> Option<Vec3> {
        if let Some(&c) = self.characters.get(&entity) {
            // SAFETY: the character is live.
            return Some(get(|v| unsafe {
                JPH_CharacterVirtual_GetLinearVelocity(c, v)
            }));
        }
        let id = self.structure.bodies.get(&entity)?.0;
        // SAFETY: the body is live.
        Some(get(|v| unsafe {
            JPH_BodyInterface_GetLinearVelocity(self.bodies, id, v)
        }))
    }

    /// Angular velocity of a body in radians per second, about each axis. A character has none.
    #[must_use]
    pub fn angular_velocity(&self, entity: Entity) -> Option<Vec3> {
        let id = self.structure.bodies.get(&entity)?.0;
        Some(self.motion(id).3)
    }

    /// Moves a body there at once, and keeps its velocity. A dynamic body wakes, and so does what
    /// rested against it where it was or touches it where it is. Joints pull it back on the next
    /// step.
    ///
    /// # Errors
    /// If the entity has no body, a number is NaN or infinite, the rotation isn't of length one, or
    /// the position is beyond [`limits::LARGEST`]. Then nothing changes.
    pub fn set_transform(&mut self, entity: Entity, at: Transform) -> Result<(), SetError> {
        let &(id, ref body) = self.structure.bodies.get(&entity).ok_or(SetError::NoBody)?;
        if !is_finite(&at) {
            return Err(SetError::NonFinite);
        }
        if !limits::is_rotation(at.rotation) {
            return Err(SetError::Invalid("a rotation needs length one"));
        }
        if !limits::within(at.position, LARGEST) {
            return Err(SetError::Invalid("a body is too far away"));
        }
        let wake = if body.motion == Motion::Dynamic {
            JPH_Activation_Activate
        } else {
            JPH_Activation_DontActivate
        };
        self.touched = true;
        let was = self.bounds(id);
        self.write_body(id, Write::Pose(at, wake));
        self.wake_near(&was);
        // Jolt finds no contact between a static body and a sleeping one, so what it now overlaps
        // would stay inside it.
        self.wake_near(&self.bounds(id));
        Ok(())
    }

    /// Sets the linear velocity of a dynamic body, in metres per second, and wakes it. Its spin
    /// stays.
    ///
    /// # Errors
    /// If the entity has no body, the body is static, a number is NaN or infinite, or the speed is
    /// beyond [`limits::FASTEST_BODY`], which Jolt would cut. Then nothing changes.
    pub fn set_velocity(&mut self, entity: Entity, linear: Vec3) -> Result<(), SetError> {
        let &(id, ref body) = self.structure.bodies.get(&entity).ok_or(SetError::NoBody)?;
        if body.motion != Motion::Dynamic {
            return Err(SetError::Invalid("a static body doesn't move"));
        }
        if !is_finite(&linear) {
            return Err(SetError::NonFinite);
        }
        if linear.length_squared() > FASTEST_BODY * FASTEST_BODY {
            return Err(SetError::Invalid("a body is too fast"));
        }
        self.touched = true;
        self.write_body(id, Write::Linear(linear));
        Ok(())
    }

    /// Sets the angular velocity of a dynamic body, in radians per second about each axis, and
    /// wakes it. Its linear velocity stays.
    ///
    /// # Errors
    /// If the entity has no body, the body is static, a number is NaN or infinite, or the spin is
    /// beyond [`limits::FASTEST_SPIN`], which Jolt would cut. Then nothing changes.
    pub fn set_angular_velocity(&mut self, entity: Entity, angular: Vec3) -> Result<(), SetError> {
        let &(id, ref body) = self.structure.bodies.get(&entity).ok_or(SetError::NoBody)?;
        if body.motion != Motion::Dynamic {
            return Err(SetError::Invalid("a static body doesn't move"));
        }
        if !is_finite(&angular) {
            return Err(SetError::NonFinite);
        }
        if angular.length_squared() > FASTEST_SPIN * FASTEST_SPIN {
            return Err(SetError::Invalid("a body spins too fast"));
        }
        self.touched = true;
        self.write_body(id, Write::Angular(angular));
        Ok(())
    }

    /// Puts a pose, with how to wake, or a velocity, which wakes, in the live body `id`.
    fn write_body(&self, id: u32, write: Write) {
        // SAFETY: the callers pass the id of a live body, and the pointers are to locals.
        unsafe {
            match write {
                Write::Pose(at, wake) => {
                    let (position, rotation) = (vec(at.position), quat(at.rotation));
                    JPH_BodyInterface_SetPositionAndRotation(
                        self.bodies,
                        id,
                        &position,
                        &rotation,
                        wake,
                    );
                }
                Write::Linear(linear) => {
                    JPH_BodyInterface_SetLinearVelocity(self.bodies, id, &vec(linear));
                    JPH_BodyInterface_ActivateBody(self.bodies, id);
                }
                Write::Angular(angular) => {
                    let mut spin = vec(angular);
                    JPH_BodyInterface_SetAngularVelocity(self.bodies, id, &raw mut spin);
                    JPH_BodyInterface_ActivateBody(self.bodies, id);
                }
            }
        }
    }

    /// Whether a body rests and costs nothing. `None` for anything but a body.
    #[must_use]
    pub fn is_asleep(&self, entity: Entity) -> Option<bool> {
        let id = self.structure.bodies.get(&entity)?.0;
        // SAFETY: the body is live.
        Some(unsafe { !JPH_BodyInterface_IsActive(self.bodies, id) })
    }

    /// What a character stands on. `None` for anything but a character.
    #[must_use]
    pub fn ground(&self, entity: Entity) -> Option<Ground> {
        let c = *self.characters.get(&entity)?;
        // SAFETY: the character is live.
        let state = unsafe { JPH_CharacterBase_GetGroundState(c.cast()) };
        Some(if state == JPH_GroundState_OnGround {
            Ground::Firm
        } else if state == JPH_GroundState_OnSteepGround {
            Ground::TooSteep
        } else if state == JPH_GroundState_NotSupported {
            Ground::Unsupported
        } else {
            Ground::Air
        })
    }

    fn create_body(&mut self, entity: Entity, id: u32, body: &Body) {
        // SAFETY: the system is live, all pointers are to live locals, and Jolt keeps its own
        // reference to the shape.
        unsafe {
            let shape = create_shape(&body.shape);
            assert!(!shape.is_null(), "Jolt refused the shape {:?}", body.shape);
            let (motion, layer) = match body.motion {
                Motion::Static => (JPH_MotionType_Static, FIXED),
                Motion::Dynamic => (JPH_MotionType_Dynamic, MOVING),
            };
            let settings = JPH_BodyCreationSettings_Create3(
                shape,
                &vec(body.at.position),
                &quat(body.at.rotation),
                motion,
                layer,
            );
            JPH_BodyCreationSettings_SetLinearVelocity(settings, &vec(body.linear));
            JPH_BodyCreationSettings_SetAngularVelocity(settings, &vec(body.angular));
            JPH_BodyCreationSettings_SetFriction(settings, body.friction);
            JPH_BodyCreationSettings_SetRestitution(settings, body.restitution);
            // For queries. Not in Jolt's state stream, and never changes.
            JPH_BodyCreationSettings_SetUserData(settings, entity.to_bits());
            let created = JPH_BodyInterface_CreateBodyWithID(self.bodies, id, settings);
            assert!(!created.is_null(), "Jolt has no room for body {id:#x}");
            JPH_BodyInterface_AddBody(self.bodies, id, JPH_Activation_Activate);
            JPH_BodyCreationSettings_Destroy(settings);
            JPH_Shape_Destroy(shape);
        }
    }

    fn create_joint(&mut self, id: JointId, joint: &Joint) {
        let body = |e| {
            // SAFETY: the system is live. The callers checked that both bodies exist.
            unsafe {
                JPH_PhysicsSystem_GetBodyPtr(self.system, self.structure.bodies[e].0).cast_mut()
            }
        };
        // SAFETY: both bodies are live, and zero is valid for every field before `Init` sets it.
        unsafe {
            let mut s: JPH_SwingTwistConstraintSettings = std::mem::zeroed();
            JPH_SwingTwistConstraintSettings_Init(&raw mut s);
            // Unique, so that the solver's order doesn't depend on the order of the list.
            s.base.constraintPriority = id.0;
            s.space = JPH_ConstraintSpace_LocalToBodyCOM;
            (s.position1, s.position2) = (vec(joint.anchor_a), vec(joint.anchor_b));
            (s.twistAxis1, s.twistAxis2) = (vec(Vec3::Y), vec(Vec3::Y));
            (s.planeAxis1, s.planeAxis2) = (vec(Vec3::X), vec(Vec3::X));
            (s.normalHalfConeAngle, s.planeHalfConeAngle) = (joint.cone, joint.cone);
            [s.twistMinAngle, s.twistMaxAngle] = joint.twist;
            let created =
                JPH_SwingTwistConstraint_Create(&raw const s, body(&joint.a), body(&joint.b));
            JPH_PhysicsSystem_AddConstraint(self.system, created.cast());
            self.joints.insert(id, created.cast());
        }
    }

    fn destroy_joint(&mut self, id: JointId) {
        let joint = self.joints.remove(&id).expect("the lists of joints agree");
        // SAFETY: the joint is live, and nothing else refers to it.
        unsafe {
            JPH_PhysicsSystem_RemoveConstraint(self.system, joint);
            JPH_Constraint_Destroy(joint);
        }
    }

    fn create_character(&mut self, entity: Entity, id: u32, position: Vec3) {
        // SAFETY: the system is live, and Jolt keeps its own reference to the shape.
        unsafe {
            let shape: *mut JPH_Shape =
                JPH_CapsuleShape_Create(CHARACTER_HALF, CHARACTER_RADIUS).cast();
            let s = character_settings(shape, id);
            let c = JPH_CharacterVirtual_Create(
                &raw const s,
                &vec(position),
                &quat(Quat::IDENTITY),
                0,
                self.system,
            );
            JPH_Shape_Destroy(shape);
            self.characters.insert(entity, c);
        }
    }

    fn clear_joints_and_characters(&mut self) {
        for id in self.joints.keys().copied().collect::<Vec<_>>() {
            self.destroy_joint(id);
        }
        for (_, c) in std::mem::take(&mut self.characters) {
            // SAFETY: the character was live and nothing else refers to it.
            unsafe { JPH_CharacterBase_Destroy(c.cast()) };
        }
    }

    /// Makes the objects in Jolt those of `target`. Bodies in both stay, the state stream sets them.
    fn rebuild(&mut self, target: Structure) {
        self.clear_joints_and_characters();
        let before = std::mem::replace(&mut self.structure, target);
        let same =
            |a: &BTreeMap<Entity, (u32, Body)>, e: &Entity, b: &(u32, Body)| a.get(e) == Some(b);
        for (e, body) in &before.bodies {
            if !same(&self.structure.bodies, e, body) {
                // SAFETY: the body is live, and no joint refers to it any more.
                unsafe { JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, body.0) };
            }
        }
        let missing: Vec<_> = self
            .structure
            .bodies
            .iter()
            .filter(|(e, b)| !same(&before.bodies, e, b))
            .collect();
        let missing: Vec<_> = missing.into_iter().map(|(e, b)| (*e, b.clone())).collect();
        for (entity, (id, body)) in &missing {
            self.create_body(*entity, *id, body);
        }
        for (id, joint) in self.structure.joints.clone() {
            self.create_joint(id, &joint);
        }
        for (entity, (id, position)) in self.structure.characters.clone() {
            self.create_character(entity, id, position);
        }
    }

    /// Position, rotation, linear and angular velocity of a body.
    fn motion(&self, id: u32) -> (Vec3, Quat, Vec3, Vec3) {
        let (mut linear, mut angular) = (vec(Vec3::ZERO), vec(Vec3::ZERO));
        let mut q = quat(Quat::IDENTITY);
        // SAFETY: the callers pass the id of a live body.
        let position = get(|v| unsafe { JPH_BodyInterface_GetPosition(self.bodies, id, v) });
        unsafe {
            JPH_BodyInterface_GetRotation(self.bodies, id, &raw mut q);
            JPH_BodyInterface_GetLinearAndAngularVelocity(
                self.bodies,
                id,
                &raw mut linear,
                &raw mut angular,
            );
        }
        (position, from_quat(q), from_vec(linear), from_vec(angular))
    }

    /// Every pose and velocity, to find a NaN. Jolt's stream is bytes, so the codec can't see one.
    fn check(&self, out: &mut Writer) -> Result<(), CodecError> {
        if self.refused {
            return Err(CodecError::NonFinite);
        }
        if self.crowded {
            return Err(CodecError::Invalid(format!(
                "a step had more contacts than Jolt has room for ({MAX_CONTACTS}, \
                 or {MAX_PAIRS} pairs of bodies). Load a snapshot to go on"
            )));
        }
        for &(id, _) in self.structure.bodies.values() {
            out.value(&self.motion(id))?;
        }
        for entity in self.characters.keys() {
            out.value(&(
                self.transform(*entity).map(|t| t.position),
                self.velocity(*entity),
            ))?;
        }
        Ok(())
    }
}

/// Jolt's defaults, apart from the shape, the id and the mass. Written out, because
/// `JPH_CharacterVirtualSettings_Init` leaks an empty shape and its settings on every call.
fn character_settings(shape: *const JPH_Shape, id: u32) -> JPH_CharacterVirtualSettings {
    JPH_CharacterVirtualSettings {
        base: JPH_CharacterBaseSettings {
            up: vec(Vec3::Y),
            // Contacts at any height can support the character.
            supportingVolume: JPH_Plane {
                normal: vec(Vec3::Y),
                distance: -1.0e10,
            },
            maxSlopeAngle: 50.0 * (std::f32::consts::PI / 180.0),
            enhancedInternalEdgeRemoval: false,
            shape,
        },
        // Zero would mean the next number of a counter shared by the whole process.
        ID: id + 1,
        mass: CHARACTER_MASS,
        maxStrength: 100.0,
        shapeOffset: vec(Vec3::ZERO),
        backFaceMode: JPH_BackFaceMode_CollideWithBackFaces,
        predictiveContactDistance: 0.1,
        maxCollisionIterations: 5,
        maxConstraintIterations: 15,
        minTimeRemaining: 1.0e-4,
        collisionTolerance: 1.0e-3,
        characterPadding: 0.02,
        maxNumHits: MAX_HITS,
        hitReductionCosMaxAngle: 0.999,
        penetrationRecoverySpeed: 1.0,
        innerBodyShape: null(),
        innerBodyIDOverride: u32::MAX,
        innerBodyLayer: 0,
    }
}

/// Null if Jolt refuses the numbers.
///
/// # Safety
/// Jolt is initialised. The caller destroys the shape.
unsafe fn create_shape(shape: &Shape) -> *mut JPH_Shape {
    // SAFETY: the pointers are to live values, and Jolt copies the samples.
    unsafe {
        match shape {
            Shape::Box { half } => {
                let smallest = kepler_math::f32::min(half.x, kepler_math::f32::min(half.y, half.z));
                // Rounds the edges, which makes contacts cheaper. Must be smaller than the box.
                let rounding = kepler_math::f32::min(0.02, smallest * 0.5);
                JPH_BoxShape_Create(&vec(*half), rounding).cast()
            }
            Shape::Sphere { radius } => JPH_SphereShape_Create(*radius).cast(),
            Shape::Capsule { half, radius } => JPH_CapsuleShape_Create(*half, *radius).cast(),
            Shape::Terrain(t) => {
                let edge = -t.half_edge();
                let settings = JPH_HeightFieldShapeSettings_Create(
                    t.heights.as_ptr(),
                    &vec(Vec3::new(edge, 0.0, edge)),
                    &vec(Vec3::new(t.spacing, 1.0, t.spacing)),
                    t.side,
                    null(),
                );
                let shape = JPH_HeightFieldShapeSettings_CreateShape(settings);
                JPH_ShapeSettings_Destroy(settings.cast());
                shape.cast()
            }
        }
    }
}

/// The checks of a load leave Jolt no reason to refuse its state. If it does, they are wrong.
fn refused() -> CodecError {
    CodecError::Invalid("Jolt can't read its state".into())
}

impl Physics {
    /// Jolt refuses some states, and reads past the end of others but still says yes. Both are an
    /// error. `bytes` passed [`state::check_system`] for the objects the system has now, or hold no
    /// bodies: Jolt trusts the rest of what it reads.
    fn restore_system(&mut self, bytes: &[u8]) -> Result<(), CodecError> {
        let stream = Recorder::playing(bytes);
        // SAFETY: the system and the stream are live, and the bytes are as above.
        if !unsafe { JPH_PhysicsSystem_RestoreState(self.system, stream.0) } || stream.failed() {
            return Err(refused());
        }
        Ok(())
    }
}

impl Part for Physics {
    fn save(&self, out: &mut Writer) -> Result<(), CodecError> {
        self.check(&mut Writer::checking())?;
        out.value(&self.gravity)?;
        out.value(&self.structure)?;
        let stream = Recorder::new();
        // SAFETY: the system and the stream are live. No body list means all bodies.
        unsafe {
            JPH_PhysicsSystem_SaveState(
                self.system,
                stream.0,
                JPH_StateRecorderState_All,
                null(),
                0,
            )
        };
        out.bytes(&stream.bytes())?;
        for &c in self.characters.values() {
            let stream = Recorder::new();
            // SAFETY: the character and the stream are live.
            unsafe { JPH_CharacterVirtual_SaveState(c, stream.0) };
            out.bytes(&stream.bytes())?;
        }
        Ok(())
    }

    /// Checks everything first, so nothing changes if there is an error.
    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError> {
        let gravity = input.value()?;
        if !limits::is_gravity(gravity) {
            return Err(CodecError::Invalid(
                "gravity isn't along Y, or too strong".into(),
            ));
        }
        let target: Structure = input.value()?;
        if !target.is_valid() {
            return Err(CodecError::Invalid(
                "the physics objects don't fit together".into(),
            ));
        }
        let system = input.bytes()?;
        state::check_system(system, gravity, &target)?;
        let mut characters = Vec::new();
        for _ in 0..target.characters.len() {
            let bytes = input.bytes()?;
            state::check_character(bytes)?;
            characters.push(bytes);
        }

        self.gravity = gravity;
        self.rebuild(target);
        self.restore_system(system)?;
        for (&c, bytes) in self.characters.values().zip(characters) {
            let stream = Recorder::playing(bytes);
            // SAFETY: the character and the stream are live.
            unsafe { JPH_CharacterVirtual_RestoreState(c, stream.0) };
            if stream.failed() {
                return Err(refused());
            }
        }
        (self.touched, self.refused, self.crowded) = (false, false, false);
        Ok(())
    }

    fn check_finite(&self) -> Result<(), CodecError> {
        // Gravity and the descriptions are finite since they came in.
        self.check(&mut Writer::checking())
    }

    fn take_touched(&mut self) -> bool {
        std::mem::take(&mut self.touched)
    }

    fn despawn(&mut self, entity: Entity) {
        self.remove_body(entity);
        self.remove_character(entity);
    }

    fn entities(&self) -> Vec<Entity> {
        let s = &self.structure;
        s.bodies
            .keys()
            .chain(s.characters.keys())
            .copied()
            .collect()
    }
}

impl Drop for Physics {
    fn drop(&mut self) {
        self.clear_joints_and_characters();
        // SAFETY: everything is live until here. The system goes before what it uses.
        unsafe {
            for (id, _) in self.structure.bodies.values() {
                JPH_BodyInterface_RemoveAndDestroyBody(self.bodies, *id);
            }
            {
                let _lock = lock_systems();
                JPH_PhysicsSystem_Destroy(self.system);
            }
            JPH_JobSystem_Destroy(self.jobs);
            JPH_TempAllocator_Destroy(self.memory);
            JPH_ShapeFilter_Destroy(self.shapes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// So that an update of Jolt can't change its defaults without us.
    #[test]
    fn character_settings_are_the_defaults_of_jolt() {
        let _jolt = Physics::default();
        // SAFETY: Jolt is initialised, and zero is valid for every field. This leaks, once.
        let theirs = unsafe {
            let mut s: JPH_CharacterVirtualSettings = std::mem::zeroed();
            JPH_CharacterVirtualSettings_Init(&raw mut s);
            s
        };
        let mut ours = character_settings(theirs.base.shape, 0);
        assert_eq!(ours.ID, 1, "zero is not an id");
        (ours.ID, ours.mass) = (theirs.ID, theirs.mass);
        assert_eq!(format!("{ours:?}"), format!("{theirs:?}"));
    }

    /// The checks of a load would refuse this, so only a bug in them lets Jolt see it.
    #[test]
    fn a_state_that_ends_too_early_is_refused() {
        // `EStateRecorderState::Global` without the gravity and the time step. Jolt says yes.
        let short = [1];
        assert_eq!(
            Physics::default().restore_system(&short),
            Err(refused()),
            "the stream ran out"
        );
    }

    /// Two balls on a joint, terrain and a character.
    fn example() -> Physics {
        let mut entities = kepler_ecs::World::new();
        let [a, b, c, d] = std::array::from_fn(|_| entities.spawn());
        let mut p = Physics::default();
        let ball = Shape::Sphere { radius: 0.5 };
        for (e, x) in [(a, 0.0), (b, 2.0)] {
            p.add_body(e, Body::new(ball.clone(), Motion::Dynamic, Vec3::X * x));
        }
        let heights = crate::Heights::new(4, 1.0, vec![0.0; 16]).unwrap();
        let ground = Body::new(Shape::Terrain(heights), Motion::Static, Vec3::Y * -5.0);
        p.add_body(c, ground);
        p.add_joint(Joint {
            a,
            b,
            anchor_a: Vec3::X,
            anchor_b: -Vec3::X,
            cone: 0.5,
            twist: [-0.1, 0.1],
        });
        p.add_character(d, Vec3::Y * 9.0);
        p
    }

    fn save_and_load(change: impl FnOnce(&mut Physics)) -> Result<(), CodecError> {
        let mut p = example();
        // A drop destroys the bodies that this list names, so it must name Jolt's again.
        let bodies = p.structure.bodies.clone();
        change(&mut p);

        let mut out = Writer::new();
        let saved = p.save(&mut out);
        p.structure.bodies = bodies;
        saved?;
        Physics::default().load(&mut Reader::new(out.as_bytes()))
    }

    #[test]
    fn descriptions_that_jolt_cannot_take_are_an_error() {
        type Change = fn(&mut Structure);
        fn body(s: &mut Structure, at: usize) -> &mut (u32, Body) {
            s.bodies.values_mut().nth(at).unwrap()
        }
        fn terrain(s: &mut Structure) -> &mut crate::Heights {
            match &mut body(s, 2).1.shape {
                Shape::Terrain(t) => t,
                _ => unreachable!(),
            }
        }
        assert_eq!(save_and_load(|_| ()), Ok(()));
        let changes: [(&str, Change); 25] = [
            ("too few heights", |s| terrain(s).heights.truncate(15)),
            ("a side too long", |s| terrain(s).side = 64),
            ("no spacing", |s| terrain(s).spacing = 0.0),
            ("moving terrain", |s| body(s, 2).1.motion = Motion::Dynamic),
            ("a negative radius", |s| {
                body(s, 0).1.shape = Shape::Sphere { radius: -1.0 };
            }),
            ("a flat box", |s| {
                let half = Vec3::new(1.0, 0.0, 1.0);
                body(s, 0).1.shape = Shape::Box { half };
            }),
            ("an empty capsule", |s| {
                body(s, 0).1.shape = Shape::Capsule {
                    half: 0.0,
                    radius: 1.0,
                };
            }),
            ("an endless edge", |s| terrain(s).spacing = f32::MAX),
            ("a hole", |s| terrain(s).heights[3] = f32::MAX),
            ("a huge ball", |s| {
                body(s, 0).1.shape = Shape::Sphere { radius: 1.0e6 };
            }),
            ("a needle", |s| {
                body(s, 0).1.shape = Shape::Capsule {
                    half: 50.0,
                    radius: 0.01,
                };
            }),
            ("too far", |s| body(s, 0).1.at.position.z = f32::MAX),
            ("too fast", |s| body(s, 0).1.linear.y = f32::MIN),
            ("too much spin", |s| body(s, 0).1.angular.y = 1.0e30),
            ("too bouncy", |s| body(s, 0).1.restitution = 1.0e30),
            ("an anchor too far out", |s| s.joints[0].1.anchor_b.x = 50.0),
            ("a far character", |s| {
                s.characters.values_mut().next().unwrap().1.x = 1.0e30;
            }),
            ("no twist", |s| s.joints[0].1.twist = [-1.0e30, 1.0e30]),
            ("no rotation", |s| body(s, 0).1.at.rotation.w = 0.0),
            ("negative friction", |s| body(s, 0).1.friction = -1.0),
            ("two bodies in a slot", |s| body(s, 0).0 = body(s, 1).0),
            ("a cone past half a turn", |s| s.joints[0].1.cone = 4.0),
            ("twist out of order", |s| s.joints[0].1.twist = [0.1, -0.1]),
            ("a joint to itself", |s| s.joints[0].1.b = s.joints[0].1.a),
            ("a character with a body", |s| {
                let (e, c) = (*s.bodies.keys().next().unwrap(), s.characters.pop_last());
                s.characters.insert(e, c.unwrap().1);
            }),
        ];
        for (name, change) in changes {
            assert!(
                matches!(
                    save_and_load(|p| change(&mut p.structure)),
                    Err(CodecError::Invalid(_))
                ),
                "{name}"
            );
        }
    }

    #[test]
    fn a_body_too_many_changes_nothing() {
        let mut entities = kepler_ecs::World::new();
        let mut p = Physics::default();
        p.structure.slots = vec![(1, true); MAX_BODIES];
        let body = Body::new(Shape::Sphere { radius: 0.5 }, Motion::Static, Vec3::ZERO);
        let add = std::panic::AssertUnwindSafe(|| p.add_body(entities.spawn(), body));
        assert!(std::panic::catch_unwind(add).is_err());
        assert_eq!(p.structure.slots.len(), MAX_BODIES);
        assert!(p.structure.bodies.is_empty());
    }

    #[test]
    fn a_slot_out_of_numbers_is_free_again_after_a_step() {
        let mut entities = kepler_ecs::World::new();
        let e = entities.spawn();
        let mut p = Physics::default();
        let body = Body::new(Shape::Sphere { radius: 0.5 }, Motion::Static, Vec3::ZERO);
        for _ in 0..3 {
            for _ in 0..256 {
                p.add_body(e, body.clone());
                p.remove_body(e);
            }
            assert_eq!(p.structure.slots.len(), 2);
            p.step(&BTreeMap::new());
            assert_eq!(p.structure.slots[0], (0, false));
        }
    }

    #[test]
    fn gravity_that_is_not_vertical_or_not_that_of_jolt_is_an_error() {
        let sideways = save_and_load(|p| {
            p.gravity = Vec3::X;
            // SAFETY: the system is live.
            unsafe { JPH_PhysicsSystem_SetGravity(p.system, &vec(p.gravity)) };
        });
        let other = save_and_load(|p| p.gravity = Vec3::Y * -1.0);
        let strong = save_and_load(|p| {
            p.gravity = Vec3::Y * 1.0e30;
            // SAFETY: the system is live.
            unsafe { JPH_PhysicsSystem_SetGravity(p.system, &vec(p.gravity)) };
        });
        for loaded in [sideways, other, strong] {
            assert!(matches!(loaded, Err(CodecError::Invalid(_))), "{loaded:?}");
        }
    }

    /// The descriptions are fine, but the poses in the stream of Jolt aren't.
    #[test]
    fn a_body_where_no_run_leads_is_an_error() {
        type Change = fn(&Physics, u32);
        let changes: [Change; 2] = [
            |p, id| {
                let mut far = vec(Vec3::X * 1.0e30);
                // SAFETY: the body is live.
                unsafe {
                    JPH_BodyInterface_SetPosition(
                        p.bodies,
                        id,
                        &raw mut far,
                        JPH_Activation_DontActivate,
                    );
                }
            },
            |p, id| {
                let mut long = quat(Quat {
                    x: 1.0e10,
                    ..Quat::IDENTITY
                });
                // SAFETY: as above.
                unsafe {
                    JPH_BodyInterface_SetRotation(
                        p.bodies,
                        id,
                        &raw mut long,
                        JPH_Activation_DontActivate,
                    );
                }
            },
        ];
        for change in changes {
            let loaded =
                save_and_load(|p| change(p, p.structure.bodies.values().next().unwrap().0));
            assert!(matches!(loaded, Err(CodecError::Invalid(_))), "{loaded:?}");
        }
    }

    /// Jolt would make room for four billion contacts, or read past the end.
    #[test]
    fn damaged_bytes_of_a_character_are_an_error_or_harmless() {
        const FIXED_PART: usize = 97;
        const CONTACT: usize = 73;
        let mut entities = kepler_ecs::World::new();
        let (floor, walker) = (entities.spawn(), entities.spawn());
        let half = Vec3::new(5.0, 1.0, 5.0);
        let mut p = Physics::default();
        p.add_body(
            floor,
            Body::new(Shape::Box { half }, Motion::Static, -Vec3::Y),
        );
        p.add_character(walker, Vec3::Y * 0.9);
        let walk = BTreeMap::from([(walker, [1.0, 0.0])]);
        (0..30).for_each(|_| p.step(&walk));
        let mut out = Writer::new();
        p.save(&mut out).unwrap();
        let good = out.into_bytes();

        // The character comes last, and stands on one contact.
        let start = good.len() - CONTACT - FIXED_PART;
        let count = start + FIXED_PART - 4;
        assert_eq!(good[count..count + 4], 1u32.to_le_bytes());
        let load = |bytes: &[u8]| {
            let mut p = Physics::default();
            p.load(&mut Reader::new(bytes)).map(|()| p)
        };
        assert!(load(&good).is_ok());
        for contacts in [0, 2, u32::MAX] {
            let mut bad = good.clone();
            bad[count..count + 4].copy_from_slice(&contacts.to_le_bytes());
            assert!(load(&bad).is_err(), "{contacts} contacts");
        }
        for at in start..good.len() {
            for flip in [0x01, 0x80, 0xff] {
                let mut bad = good.clone();
                bad[at] ^= flip;
                if let Ok(mut p) = load(&bad) {
                    (0..3).for_each(|_| p.step(&walk));
                }
            }
        }
    }

    /// A load checks these before the stream of Jolt, which only checks itself.
    #[test]
    fn ids_that_no_call_gives_are_not_valid() {
        type Change = fn(&mut Structure);
        let p = example();
        let mut out = Writer::new();
        out.value(&p.structure).unwrap();
        let copy = || -> Structure { Reader::new(out.as_bytes()).value().unwrap() };
        assert!(copy().is_valid());
        let changes: [(&str, Change); 3] = [
            ("a body from an older use of its slot", |s| {
                s.slots[0].0 += 1
            }),
            ("a joint not made yet", |s| {
                s.joints[0].0 = JointId(s.next_joint)
            }),
            ("a character not made yet", |s| {
                let next = s.next_character;
                s.characters.values_mut().next().unwrap().0 = next;
            }),
        ];
        for (name, change) in changes {
            let mut s = copy();
            change(&mut s);
            assert!(!s.is_valid(), "{name}");
        }
    }

    /// Jolt's stream is bytes, so the check asks Jolt for each pose and velocity.
    #[test]
    fn a_nan_that_jolt_holds_is_found() {
        let mut entities = kepler_ecs::World::new();
        let mut p = Physics::new(Vec3::ZERO);
        let mut ball = Body::new(Shape::Sphere { radius: 0.5 }, Motion::Dynamic, Vec3::ZERO);
        ball.angular = Vec3::new(0.0, 1.25, 0.0);
        p.add_body(entities.spawn(), ball);
        assert_eq!(p.check_finite(), Ok(()));
        let mut out = Writer::new();
        p.save(&mut out).unwrap();
        let mut input = Reader::new(out.as_bytes());
        let _: Vec3 = input.value().unwrap();
        let _: Structure = input.value().unwrap();
        let mut system = input.bytes().unwrap().to_vec();
        // The angular velocity, as Jolt writes it. Jolt takes the bytes as they are.
        let spin = 1.25f32.to_le_bytes();
        let at = system.windows(4).position(|w| w == spin).unwrap();
        system[at..at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        p.restore_system(&system).unwrap();
        assert_eq!(p.check_finite(), Err(CodecError::NonFinite));
    }

    /// The world looks for a NaN in a part only after a change, so each change must say so once.
    #[test]
    fn a_change_is_touched_once() {
        let mut entities = kepler_ecs::World::new();
        let mut p = Physics::default();
        assert!(p.take_touched(), "a new one");
        assert!(!p.take_touched());
        let ball = Body::new(Shape::Sphere { radius: 0.5 }, Motion::Dynamic, Vec3::ZERO);
        let e = entities.spawn();
        p.add_body(e, ball);
        assert!(p.take_touched());
        assert!(!p.take_touched());
        p.set_transform(e, Transform::default()).unwrap();
        assert!(p.take_touched(), "a new pose");
        p.set_velocity(e, Vec3::X).unwrap();
        assert!(p.take_touched(), "a new velocity");
        p.set_angular_velocity(e, Vec3::X).unwrap();
        assert!(p.take_touched(), "a new spin");
        assert!(p.set_angular_velocity(e, Vec3::X * f32::NAN).is_err());
        assert!(!p.take_touched(), "a refused spin");
        assert!(p.set_velocity(e, Vec3::X * f32::NAN).is_err());
        assert!(!p.take_touched(), "a refused one");
    }

    /// The bodies beside a removed one wake, also within a gap smaller than the margin, on each
    /// side along each axis.
    #[test]
    fn what_was_within_the_margin_of_a_removed_body_wakes() {
        const MARGIN: f32 = 0.05;
        let array = |v: JPH_Vec3| [v.x, v.y, v.z];
        let mut entities = kepler_ecs::World::new();
        let e = entities.spawn();
        let mut p = Physics::new(Vec3::ZERO);
        let half = Vec3::new(0.5, 0.5, 0.5);
        p.add_body(
            e,
            Body::new(Shape::Box { half }, Motion::Dynamic, Vec3::ZERO),
        );
        let id = p.structure.bodies[&e].0;
        let near = p.bounds(id);
        let mut wakes = |axis: usize, above: bool, gap: f32| {
            let (mut min, mut max) = (array(near.min), array(near.max));
            if above {
                min[axis] = max[axis] + gap;
                max[axis] = min[axis] + 1.0;
                assert!(gap != MARGIN || min[axis] - MARGIN == array(near.max)[axis]);
            } else {
                max[axis] = min[axis] - gap;
                min[axis] = max[axis] - 1.0;
            }
            let [min, max] = [min, max].map(|[x, y, z]| vec(Vec3::new(x, y, z)));
            // Without gravity, the box rests where it is until it sleeps.
            for _ in 0..600 {
                if p.is_asleep(e) == Some(true) {
                    break;
                }
                p.step(&BTreeMap::new());
            }
            assert_eq!(p.is_asleep(e), Some(true));
            assert_eq!(p.bounds(id).max.x, near.max.x, "it stays where it was");
            p.wake_near(&JPH_AABox { min, max });
            p.is_asleep(e) == Some(false)
        };
        for axis in 0..3 {
            for above in [true, false] {
                let case = format!("axis {axis}, above {above}");
                assert!(wakes(axis, above, 0.0), "touching, {case}");
                assert!(wakes(axis, above, MARGIN * 0.5), "a small gap, {case}");
                assert!(wakes(axis, above, MARGIN), "exactly the margin, {case}");
                assert!(!wakes(axis, above, MARGIN * 2.0), "a larger gap, {case}");
            }
        }
    }
}
