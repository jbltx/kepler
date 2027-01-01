use crate::limits::{self, FASTEST, LARGEST, LARGEST_LEVERAGE, LARGEST_MOVING, LARGEST_PROPORTION};
use kepler_ecs::Entity;
use kepler_math::{Transform, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

/// Lengths are in metres, in the range that [`limits`] gives. Every shape is centred on its body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Box {
        half: Vec3,
    },
    Sphere {
        radius: f32,
    },
    /// Along Y. `half` is half the length of the straight part.
    Capsule {
        half: f32,
        radius: f32,
    },
    /// Only for static bodies.
    Terrain(Heights),
}

impl Shape {
    pub(crate) fn has_size(&self, motion: Motion) -> bool {
        let (sizes, thinnest) = match self {
            Self::Box { half: h } => {
                let smallest = kepler_math::f32::min(h.x, kepler_math::f32::min(h.y, h.z));
                ([h.x, h.y, h.z], smallest)
            }
            Self::Sphere { radius } => ([*radius; 3], *radius),
            Self::Capsule { half, radius } => ([*half, *radius, *radius], *radius),
            // Checked when it was made.
            Self::Terrain(_) => return true,
        };
        let largest = match motion {
            Motion::Static => LARGEST,
            Motion::Dynamic => kepler_math::f32::min(LARGEST_MOVING, thinnest * LARGEST_PROPORTION),
        };
        sizes.iter().all(|&size| limits::is_size(size, largest))
    }

    /// Inertia about each axis for a mass of one, or a bit less than that.
    fn inertia(&self) -> Vec3 {
        match self {
            Self::Box { half: h } => {
                let (x, y, z) = (h.x * h.x, h.y * h.y, h.z * h.z);
                Vec3::new(y + z, x + z, x + y) / 3.0
            }
            Self::Sphere { radius } => Vec3::new(0.4, 0.4, 0.4) * (radius * radius),
            Self::Capsule { half, radius } => {
                let across = 0.25 * radius * radius + half * half / 3.0;
                Vec3::new(across, 0.4 * radius * radius, across)
            }
            // It never moves.
            Self::Terrain(_) => Vec3::ZERO,
        }
    }
}

/// Jolt computes the size of its buffers in 32 bits, which overflows from 23171 samples a side.
const MAX_SIDE: u32 = 16384;

/// A square grid of heights, row by row along X, rows along Z.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Grid")]
pub struct Heights {
    pub(crate) side: u32,
    pub(crate) spacing: f32,
    pub(crate) heights: Vec<f32>,
}

/// [`Heights`] as decoded. Jolt reads `side * side` samples whatever the length, so nothing may
/// skip the check in [`Heights::new`].
#[derive(Deserialize)]
struct Grid {
    side: u32,
    spacing: f32,
    heights: Vec<f32>,
}

impl TryFrom<Grid> for Heights {
    type Error = &'static str;
    fn try_from(g: Grid) -> Result<Self, Self::Error> {
        Self::new(g.side, g.spacing, g.heights).ok_or("the terrain isn't a valid grid")
    }
}

impl Heights {
    /// `None` unless there are `side * side` heights, `side` is a multiple of 2 from 4 to 16384, and
    /// the spacing, the heights and half the length of an edge are in the range that [`limits`]
    /// gives. So a NaN never gets into a grid.
    #[must_use]
    pub fn new(side: u32, spacing: f32, heights: Vec<f32>) -> Option<Self> {
        let fits = (4..=MAX_SIDE).contains(&side)
            && side.is_multiple_of(2)
            && heights.len() as u64 == u64::from(side) * u64::from(side)
            && limits::all_within(&heights, LARGEST)
            && limits::is_size(spacing, LARGEST);
        let grid = Self {
            side,
            spacing,
            heights,
        };
        (fits && grid.half_edge() <= LARGEST).then_some(grid)
    }

    /// From the centre to the border.
    #[allow(clippy::cast_precision_loss)] // A grid never has 2^24 samples a side.
    pub(crate) fn half_edge(&self) -> f32 {
        (self.side - 1) as f32 * self.spacing * 0.5
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Motion {
    Static,
    Dynamic,
}

/// How a body starts. Later changes live in the simulation, not here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Body {
    pub shape: Shape,
    pub motion: Motion,
    pub at: Transform,
    pub linear: Vec3,
    pub angular: Vec3,
    pub friction: f32,
    pub restitution: f32,
}

impl Body {
    #[must_use]
    pub fn new(shape: Shape, motion: Motion, position: Vec3) -> Self {
        Self {
            shape,
            motion,
            at: Transform {
                position,
                ..Transform::default()
            },
            linear: Vec3::ZERO,
            angular: Vec3::ZERO,
            friction: 0.6,
            restitution: 0.0,
        }
    }

    /// Why [`Physics::add_body`](crate::Physics::add_body) would panic on this body, if it
    /// would. A caller that builds bodies from data asks here first. A NaN is out of every range.
    #[must_use]
    pub fn fault(&self) -> Option<&'static str> {
        if self.motion != Motion::Static && matches!(self.shape, Shape::Terrain(_)) {
            Some("terrain can't move")
        } else if !self.shape.has_size(self.motion) {
            Some("a shape is too small, too large or too thin")
        } else if !limits::is_rotation(self.at.rotation) {
            Some("a rotation needs length one")
        } else if !limits::within(self.at.position, LARGEST) {
            Some("a body is too far away")
        } else if !(limits::within(self.linear, FASTEST) && limits::within(self.angular, FASTEST)) {
            Some("a body is too fast")
        } else if !(limits::is_surface(self.friction) && limits::is_surface(self.restitution)) {
            Some("friction or restitution is out of range")
        } else {
            None
        }
    }

    /// Whether a joint can hold the body there.
    fn has_anchor(&self, at: Vec3) -> bool {
        if self.motion == Motion::Static {
            return limits::within(at, LARGEST);
        }
        let (x, y, z) = (at.x * at.x, at.y * at.y, at.z * at.z);
        let inertia = self.shape.inertia();
        let leverage = (y + z) / inertia.x + (x + z) / inertia.y + (x + y) / inertia.z;
        x + y + z <= LARGEST_MOVING * LARGEST_MOVING && leverage <= LARGEST_LEVERAGE
    }
}

/// A ball joint that limits swing to a cone and twist to a range, both about each body's Y axis.
/// Enough for ragdolls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Joint {
    pub a: Entity,
    pub b: Entity,
    /// In the space of each body. How far out it can be on a dynamic body depends on the shape, see
    /// [`limits::LARGEST_LEVERAGE`].
    pub anchor_a: Vec3,
    pub anchor_b: Vec3,
    /// Radians from the axis to the edge of the cone, up to half a turn.
    pub cone: f32,
    /// Lowest and highest angle in radians, up to half a turn each way.
    pub twist: [f32; 2],
}

impl Joint {
    /// Takes the bodies of `a` and `b`.
    pub(crate) fn fault(&self, a: &Body, b: &Body) -> Option<&'static str> {
        let [low, high] = self.twist;
        if self.a == self.b {
            Some("a joint needs two bodies")
        } else if !(0.0..=PI).contains(&self.cone) || !(-PI <= low && low <= high && high <= PI) {
            Some("the limits of a joint don't make sense")
        } else if !(a.has_anchor(self.anchor_a) && b.has_anchor(self.anchor_b)) {
            Some("an anchor is too far from its body")
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct JointId(pub(crate) u32);

/// What a character stands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ground {
    Firm,
    TooSteep,
    /// Touches something that doesn't hold it.
    Unsupported,
    Air,
}
