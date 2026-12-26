use kepler_ecs::Entity;
use kepler_math::{Transform, Vec3};
use serde::{Deserialize, Serialize};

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

/// A square grid of heights, row by row along X, rows along Z.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Heights {
    pub(crate) side: u32,
    pub(crate) spacing: f32,
    pub(crate) heights: Vec<f32>,
}

impl Heights {
    /// `None` unless there are `side * side` finite heights, `side` is a multiple of 2 from 4 up,
    /// and `spacing` is above zero.
    #[must_use]
    pub fn new(side: u32, spacing: f32, heights: Vec<f32>) -> Option<Self> {
        let fits = side >= 4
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
    /// Radians from the axis to the edge of the cone.
    pub cone: f32,
    pub twist: [f32; 2],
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
