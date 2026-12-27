use core::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};
use serde::{Deserialize, Serialize};

/// Written out in scalar code on purpose: SIMD versions add in another order on some platforms.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);
    pub const X: Self = Self::new(1.0, 0.0, 0.0);
    pub const Y: Self = Self::new(0.0, 1.0, 0.0);
    pub const Z: Self = Self::new(0.0, 0.0, 1.0);

    #[must_use]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    #[must_use]
    pub fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    #[must_use]
    pub fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    #[must_use]
    pub fn length_squared(self) -> f32 {
        self.dot(self)
    }

    #[must_use]
    pub fn length(self) -> f32 {
        self.length_squared().sqrt()
    }

    /// `None` if the vector is too short or too long to have a direction.
    #[must_use]
    pub fn normalized(self) -> Option<Self> {
        let length = self.length();
        (length.is_normal()).then(|| self / length)
    }

    #[must_use]
    pub fn lerp(self, to: Self, t: f32) -> Self {
        self + (to - self) * t
    }

    #[must_use]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

impl Add for Vec3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f32> for Vec3 {
    type Output = Self;
    fn mul(self, k: f32) -> Self {
        Self::new(self.x * k, self.y * k, self.z * k)
    }
}
impl Div<f32> for Vec3 {
    type Output = Self;
    fn div(self, k: f32) -> Self {
        Self::new(self.x / k, self.y / k, self.z / k)
    }
}
impl Neg for Vec3 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}
impl AddAssign for Vec3 {
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}
impl SubAssign for Vec3 {
    fn sub_assign(&mut self, o: Self) {
        *self = *self - o;
    }
}

/// A rotation. Keep it at length one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quat {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Default for Quat {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Quat {
    pub const IDENTITY: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    };

    /// The identity if `axis` has no direction.
    #[must_use]
    pub fn from_axis_angle(axis: Vec3, radians: f32) -> Self {
        let Some(axis) = axis.normalized() else {
            return Self::IDENTITY;
        };
        let (sin, cos) = crate::f32::sin_cos(radians * 0.5);
        let v = axis * sin;
        Self {
            x: v.x,
            y: v.y,
            z: v.z,
            w: cos,
        }
    }

    /// The inverse, for a rotation of length one.
    #[must_use]
    pub fn conjugate(self) -> Self {
        Self {
            x: -self.x,
            y: -self.y,
            z: -self.z,
            w: self.w,
        }
    }

    /// The identity if the length is zero or not finite.
    #[must_use]
    pub fn normalized(self) -> Self {
        let length = (self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w).sqrt();
        if !length.is_normal() {
            return Self::IDENTITY;
        }
        Self {
            x: self.x / length,
            y: self.y / length,
            z: self.z / length,
            w: self.w / length,
        }
    }

    #[must_use]
    pub fn rotate(self, v: Vec3) -> Vec3 {
        let u = Vec3::new(self.x, self.y, self.z);
        let t = u.cross(v) * 2.0;
        v + t * self.w + u.cross(t)
    }
}

/// `a * b` rotates by `b` first, then by `a`.
impl Mul for Quat {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Self {
            x: self.w * o.x + self.x * o.w + self.y * o.z - self.z * o.y,
            y: self.w * o.y - self.x * o.z + self.y * o.w + self.z * o.x,
            z: self.w * o.z + self.x * o.y - self.y * o.x + self.z * o.w,
            w: self.w * o.w - self.x * o.x - self.y * o.y - self.z * o.z,
        }
    }
}

/// A position and a rotation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    pub position: Vec3,
    pub rotation: Quat,
}

impl Transform {
    #[must_use]
    pub fn apply(&self, point: Vec3) -> Vec3 {
        self.position + self.rotation.rotate(point)
    }

    #[must_use]
    pub fn inverse(&self) -> Self {
        let rotation = self.rotation.conjugate();
        Self {
            position: rotation.rotate(-self.position),
            rotation,
        }
    }
}

/// `a * b` applies `b` first, then `a`.
impl Mul for Transform {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Self {
            position: self.apply(o.position),
            rotation: self.rotation * o.rotation,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-5
    }

    #[test]
    fn a_quarter_turn_about_z_takes_x_to_y() {
        let q = Quat::from_axis_angle(Vec3::Z, core::f32::consts::FRAC_PI_2);
        assert!(close(q.rotate(Vec3::X), Vec3::Y));
        assert!(close((q * q).rotate(Vec3::X), -Vec3::X));
        assert!(close(q.conjugate().rotate(Vec3::Y), Vec3::X));
    }

    #[test]
    fn a_transform_and_its_inverse_cancel() {
        let t = Transform {
            position: Vec3::new(1.0, -2.0, 3.0),
            rotation: Quat::from_axis_angle(Vec3::new(1.0, 2.0, -1.0), 0.8),
        };
        let p = Vec3::new(4.0, 5.0, 6.0);
        assert!(close(t.inverse().apply(t.apply(p)), p));
        assert!(close((t * t.inverse()).apply(p), p));
    }

    #[test]
    fn what_has_no_direction_is_not_normalized() {
        assert_eq!(Vec3::ZERO.normalized(), None);
        assert_eq!(Vec3::new(f32::NAN, 0.0, 0.0).normalized(), None);
        assert_eq!(Vec3::new(f32::MAX, f32::MAX, 0.0).normalized(), None);
        assert_eq!(
            Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0
            }
            .normalized(),
            Quat::IDENTITY
        );
    }

    // The numbers below are exact in `f32`, so a wrong sign or operator can't hide in a tolerance.

    #[test]
    fn vectors_add_subtract_and_blend() {
        let (a, b) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(5.0, 10.0, 19.0));
        assert_eq!(a - b, Vec3::new(-4.0, -8.0, -16.0));
        assert_eq!(a.lerp(b, 0.25), Vec3::new(2.0, 4.0, 7.0));
        let mut c = a;
        c += b;
        assert_eq!(c, Vec3::new(6.0, 12.0, 22.0));
        c -= a;
        assert_eq!(c, b);
    }

    #[test]
    fn one_bad_number_makes_a_vector_not_finite() {
        assert!(Vec3::new(1.0, 2.0, 3.0).is_finite());
        for bad in [f32::NAN, f32::INFINITY] {
            assert!(!Vec3::new(bad, 0.0, 0.0).is_finite());
            assert!(!Vec3::new(0.0, bad, 0.0).is_finite());
            assert!(!Vec3::new(0.0, 0.0, bad).is_finite());
        }
    }

    #[test]
    fn quaternions_multiply_and_normalize() {
        let q = |x, y, z, w| Quat { x, y, z, w };
        let product = q(1.0, 2.0, 3.0, 4.0) * q(5.0, 6.0, 7.0, 8.0);
        assert_eq!(product, q(24.0, 48.0, 48.0, -6.0));
        // Its length is 18. No number is 1 or 2: 1 * 1 is also 1 / 1, and 2 * 2 is also 2 + 2.
        let unit = q(4.0, 8.0, 10.0, 12.0).normalized();
        assert_eq!(unit, q(4.0 / 18.0, 8.0 / 18.0, 10.0 / 18.0, 12.0 / 18.0));
    }

    #[test]
    fn a_product_of_transforms_applies_the_right_one_first() {
        let turn = Transform {
            position: Vec3::ZERO,
            rotation: Quat::from_axis_angle(Vec3::Z, core::f32::consts::FRAC_PI_2),
        };
        let shift = Transform {
            position: Vec3::X,
            rotation: Quat::IDENTITY,
        };
        assert!(close((turn * shift).apply(Vec3::X), Vec3::Y * 2.0));
        assert!(close(
            (shift * turn).apply(Vec3::X),
            Vec3::new(1.0, 1.0, 0.0)
        ));
    }
}
