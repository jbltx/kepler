use kepler_ecs::Entity;
use kepler_math::{Transform, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

/// Lengths are in metres. Every shape is centred on its body.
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
    fn has_size(&self) -> bool {
        let fits = |size: f32| size > 0.0 && size.is_finite();
        match self {
            Self::Box { half } => fits(half.x) && fits(half.y) && fits(half.z),
            Self::Sphere { radius } => fits(*radius),
            Self::Capsule { half, radius } => fits(*half) && fits(*radius),
            // Checked when it was made.
            Self::Terrain(_) => true,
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
    /// `None` unless there are `side * side` finite heights, `side` is a multiple of 2 from 4 to
    /// 16384, and `spacing` is above zero.
    #[must_use]
    pub fn new(side: u32, spacing: f32, heights: Vec<f32>) -> Option<Self> {
        let fits = (4..=MAX_SIDE).contains(&side)
            && side.is_multiple_of(2)
            && heights.len() as u64 == u64::from(side) * u64::from(side)
            && heights.iter().all(|h| h.is_finite())
            && spacing.is_normal()
            && spacing > 0.0;
        fits.then_some(Self {
            side,
            spacing,
            heights,
        })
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

    /// What Jolt can't take, and doesn't check itself. A NaN in the pose or the velocities is left
    /// to the world, which names the system that wrote it.
    pub(crate) fn fault(&self) -> Option<&'static str> {
        let q = self.at.rotation;
        let length = q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w;
        if !self.shape.has_size() {
            Some("a shape needs sizes above zero")
        } else if self.motion != Motion::Static && matches!(self.shape, Shape::Terrain(_)) {
            Some("terrain can't move")
        } else if (length - 1.0).abs() > 0.01 {
            Some("a rotation needs length one")
        } else if self.friction < 0.0 {
            Some("friction can't be negative")
        } else {
            None
        }
    }
}

/// A ball joint that limits swing to a cone and twist to a range, both about each body's Y axis.
/// Enough for ragdolls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Joint {
    pub a: Entity,
    pub b: Entity,
    /// In the space of each body.
    pub anchor_a: Vec3,
    pub anchor_b: Vec3,
    /// Radians from the axis to the edge of the cone, up to half a turn.
    pub cone: f32,
    /// Lowest and highest angle in radians, up to half a turn each way.
    pub twist: [f32; 2],
}

impl Joint {
    pub(crate) fn fault(&self) -> Option<&'static str> {
        let [low, high] = self.twist;
        if self.a == self.b {
            Some("a joint needs two bodies")
        } else if !(0.0..=PI).contains(&self.cone) || !(-PI <= low && low <= high && high <= PI) {
            Some("the limits of a joint don't make sense")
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
