use crate::{Body, Ground, Joint, JointId, Motion, Shape, TICK};
use kepler_ecs::codec::{CodecError, Reader, Writer};
use kepler_ecs::{Entity, Part};
use kepler_math::{Quat, Transform, Vec3};
#[allow(clippy::wildcard_imports)] // Every name starts with JPH_.
use oxijolt_sys::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ptr::null;
use std::sync::Once;

const MAX_BODIES: usize = 16384;
const MAX_PAIRS: u32 = 65536;
const MAX_CONTACTS: u32 = 16384;
const WORK_MEMORY: u32 = 32 << 20;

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
    /// Per slot, the last sequence number and whether a body lives there.
    slots: Vec<(u8, bool)>,
}

impl Structure {
    fn is_valid(&self) -> bool {
        let mut taken = 0;
        let bodies = self.bodies.values().all(|(id, _)| {
            taken += 1;
            let slot = self.slots.get((id & SLOT_MASK) as usize);
            slot.is_some_and(|&(sequence, used)| used && *id == body_id(sequence, id & SLOT_MASK))
        });
        let mut ids: Vec<_> = self.joints.iter().map(|j| j.0).collect();
        ids.sort_unstable();
        ids.dedup();
        bodies
            && self.slots.len() <= MAX_BODIES
            && taken == self.slots.iter().filter(|s| s.1).count()
            && ids.len() == self.joints.len()
            && ids.last().is_none_or(|id| id.0 < self.next_joint)
            && self.characters.values().all(|c| c.0 < self.next_character)
            && self.joints.iter().all(|(_, j)| {
                j.a != j.b && self.bodies.contains_key(&j.a) && self.bodies.contains_key(&j.b)
            })
    }
}

fn body_id(sequence: u8, slot: u32) -> u32 {
    u32::from(sequence) << SLOT_BITS | slot
}

/// The rigid body world. One entity has at most one body or character.
pub struct Physics {
    system: *mut JPH_PhysicsSystem,
    bodies: *mut JPH_BodyInterface,
    jobs: *mut JPH_JobSystem,
    memory: *mut JPH_TempAllocator,
    joints: BTreeMap<JointId, *mut JPH_Constraint>,
    characters: BTreeMap<Entity, *mut JPH_CharacterVirtual>,
    structure: Structure,
    gravity: Vec3,
    touched: bool,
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
    /// If Jolt can't start.
    #[must_use]
    pub fn new(gravity: Vec3) -> Self {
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
            let system = JPH_PhysicsSystem_Create(&raw const settings);
            JPH_PhysicsSystem_SetGravity(system, &vec(gravity));
            Self {
                system,
                bodies: JPH_PhysicsSystem_GetBodyInterface(system),
                jobs: JPH_JobSystemSingleThreaded_Create(0),
                memory: JPH_TempAllocator_Create(WORK_MEMORY),
                joints: BTreeMap::new(),
                characters: BTreeMap::new(),
                structure: Structure::default(),
                gravity,
                touched: true,
            }
        }
    }

    /// # Panics
    /// If the entity already has a body or a character, a dynamic body has a terrain shape, or
    /// there are too many bodies.
    pub fn add_body(&mut self, entity: Entity, body: Body) {
        self.assert_unused(entity);
        assert!(
            body.motion == Motion::Static || !matches!(body.shape, Shape::Terrain(_)),
            "terrain can't move"
        );
        self.touched = true;
        let slots = &mut self.structure.slots;
        let slot = slots.iter().position(|s| !s.1).unwrap_or_else(|| {
            slots.push((0, false));
            slots.len() - 1
        });
        assert!(slot < MAX_BODIES, "more than {MAX_BODIES} bodies");
        slots[slot] = (slots[slot].0.wrapping_add(1), true);
        let id = body_id(slots[slot].0, u32::try_from(slot).expect("checked above"));
        self.create_body(id, &body);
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
    /// If one of the two entities has no body, or they are the same.
    pub fn add_joint(&mut self, joint: Joint) -> JointId {
        assert!(joint.a != joint.b, "a joint needs two bodies");
        for e in [joint.a, joint.b] {
            assert!(
                self.structure.bodies.contains_key(&e),
                "entity {e} has no body"
            );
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
    /// If the entity already has a body or a character.
    pub fn add_character(&mut self, entity: Entity, position: Vec3) {
        self.assert_unused(entity);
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
    /// doesn't matter.
    ///
    /// # Panics
    /// If there are more contacts than Jolt has room for.
    pub fn step(&mut self, walk: &BTreeMap<Entity, [f32; 2]>) {
        self.touched = true;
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
                JPH_CharacterVirtual_UpdateGroundVelocity(c);
                let next = if JPH_CharacterBase_GetGroundState(c.cast()) == JPH_GroundState_OnGround
                {
                    get(|v| JPH_CharacterBase_GetGroundVelocity(c.cast(), v)) + Vec3::new(x, 0.0, z)
                } else {
                    let now = get(|v| JPH_CharacterVirtual_GetLinearVelocity(c, v));
                    Vec3::new(x, now.y + self.gravity.y * TICK, z)
                };
                JPH_CharacterVirtual_SetLinearVelocity(c, &vec(next));
                JPH_CharacterVirtual_ExtendedUpdate2(
                    c,
                    TICK,
                    &raw const gravity,
                    &raw const settings,
                    null(),
                    null(),
                    null(),
                    null(),
                    self.memory,
                );
            }
            let error = JPH_PhysicsSystem_Update2(self.system, TICK, 1, self.memory, self.jobs);
            assert_eq!(
                error, JPH_PhysicsUpdateError_None,
                "Jolt ran out of room for contacts"
            );
        }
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
        let mut q = quat(Quat::IDENTITY);
        // SAFETY: the body is live.
        let position = get(|v| unsafe { JPH_BodyInterface_GetPosition(self.bodies, id, v) });
        unsafe { JPH_BodyInterface_GetRotation(self.bodies, id, &raw mut q) };
        Some(Transform {
            position,
            rotation: Quat {
                x: q.x,
                y: q.y,
                z: q.z,
                w: q.w,
            },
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

    fn create_body(&mut self, id: u32, body: &Body) {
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
            let mut s: JPH_CharacterVirtualSettings = std::mem::zeroed();
            JPH_CharacterVirtualSettings_Init(&raw mut s);
            s.base.shape = shape;
            // The default comes from a counter shared by the whole process.
            s.ID = id;
            s.mass = CHARACTER_MASS;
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
        let missing: Vec<_> = missing.into_iter().map(|(_, b)| b.clone()).collect();
        for (id, body) in &missing {
            self.create_body(*id, body);
        }
        for (id, joint) in self.structure.joints.clone() {
            self.create_joint(id, &joint);
        }
        for (entity, (id, position)) in self.structure.characters.clone() {
            self.create_character(entity, id, position);
        }
    }

    /// Every pose and velocity, to find a NaN. Jolt's stream is bytes, so the codec can't see one.
    fn check(&self, out: &mut Writer) -> Result<(), CodecError> {
        for &(id, _) in self.structure.bodies.values() {
            let (mut linear, mut angular) = (vec(Vec3::ZERO), vec(Vec3::ZERO));
            let mut q = quat(Quat::IDENTITY);
            // SAFETY: the body is live.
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
            out.value(&(
                position,
                [q.x, q.y, q.z, q.w],
                from_vec(linear),
                from_vec(angular),
            ))?;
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
                #[allow(clippy::cast_precision_loss)] // A grid never has 2^24 samples a side.
                let edge = (t.side - 1) as f32 * t.spacing * -0.5;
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

    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError> {
        self.gravity = input.value()?;
        let target: Structure = input.value()?;
        if !target.is_valid() {
            return Err(CodecError::Invalid(
                "the physics objects don't fit together".into(),
            ));
        }
        self.rebuild(target);
        let refused = || CodecError::Invalid("Jolt can't read its state".into());
        let stream = Recorder::playing(input.bytes()?);
        // SAFETY: the system and the stream are live, and the objects are those of the save.
        if !unsafe { JPH_PhysicsSystem_RestoreState(self.system, stream.0) } || stream.failed() {
            return Err(refused());
        }
        for &c in self.characters.values() {
            let stream = Recorder::playing(input.bytes()?);
            // SAFETY: the character and the stream are live.
            unsafe { JPH_CharacterVirtual_RestoreState(c, stream.0) };
            if stream.failed() {
                return Err(refused());
            }
        }
        self.touched = false;
        Ok(())
    }

    fn check_finite(&self) -> Result<(), CodecError> {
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
            JPH_PhysicsSystem_Destroy(self.system);
            JPH_JobSystem_Destroy(self.jobs);
            JPH_TempAllocator_Destroy(self.memory);
        }
    }
}
