use kepler_math::{Quat, Vec3};
use std::ops::Mul;

/// A 4 by 4 matrix by columns, as in glTF. Only `+` and `*`, so it gives the same bits everywhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f32; 16]);

impl Matrix {
    pub const IDENTITY: Self = Self([
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ]);

    /// Scales first, then rotates, then moves.
    #[must_use]
    pub fn from_trs(t: Vec3, r: Quat, s: Vec3) -> Self {
        let (x, y, z, w) = (r.x, r.y, r.z, r.w);
        let (xx, yy, zz) = (x * x, y * y, z * z);
        let (xy, xz, yz) = (x * y, x * z, y * z);
        let (wx, wy, wz) = (w * x, w * y, w * z);
        Self([
            (1.0 - 2.0 * (yy + zz)) * s.x,
            2.0 * (xy + wz) * s.x,
            2.0 * (xz - wy) * s.x,
            0.0,
            2.0 * (xy - wz) * s.y,
            (1.0 - 2.0 * (xx + zz)) * s.y,
            2.0 * (yz + wx) * s.y,
            0.0,
            2.0 * (xz + wy) * s.z,
            2.0 * (yz - wx) * s.z,
            (1.0 - 2.0 * (xx + yy)) * s.z,
            0.0,
            t.x,
            t.y,
            t.z,
            1.0,
        ])
    }

    #[must_use]
    pub fn point(&self, p: Vec3) -> Vec3 {
        let m = &self.0;
        Vec3::new(
            m[0] * p.x + m[4] * p.y + m[8] * p.z + m[12],
            m[1] * p.x + m[5] * p.y + m[9] * p.z + m[13],
            m[2] * p.x + m[6] * p.y + m[10] * p.z + m[14],
        )
    }

    /// Without the move. A normal needs the inverse transpose where the scale differs by axis, but
    /// models are scaled the same way on each, and the normal is made length one after.
    #[must_use]
    pub fn vector(&self, v: Vec3) -> Vec3 {
        let m = &self.0;
        Vec3::new(
            m[0] * v.x + m[4] * v.y + m[8] * v.z,
            m[1] * v.x + m[5] * v.y + m[9] * v.z,
            m[2] * v.x + m[6] * v.y + m[10] * v.z,
        )
    }

    /// `a * weight` added to `self`, for a blend of joints.
    #[must_use]
    pub(crate) fn add_scaled(mut self, a: &Self, weight: f32) -> Self {
        for (to, from) in self.0.iter_mut().zip(a.0) {
            *to += from * weight;
        }
        self
    }

    pub(crate) const ZERO: Self = Self([0.0; 16]);
}

/// `a * b` applies `b` first, then `a`.
impl Mul for Matrix {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        let (a, b) = (&self.0, &o.0);
        let mut c = [0.0; 16];
        for col in 0..4 {
            for row in 0..4 {
                c[col * 4 + row] = a[row] * b[col * 4]
                    + a[4 + row] * b[col * 4 + 1]
                    + a[8 + row] * b[col * 4 + 2]
                    + a[12 + row] * b[col * 4 + 3];
            }
        }
        Self(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-5
    }

    #[test]
    fn trs_scales_then_rotates_then_moves() {
        let r = Quat::from_axis_angle(Vec3::Z, FRAC_PI_2);
        let m = Matrix::from_trs(Vec3::new(1.0, 2.0, 3.0), r, Vec3::new(2.0, 2.0, 2.0));
        // X scaled to 2, turned to Y, then moved.
        assert!(close(m.point(Vec3::X), Vec3::new(1.0, 4.0, 3.0)));
        assert!(close(m.vector(Vec3::X), Vec3::new(0.0, 2.0, 0.0)));
    }

    #[test]
    fn a_product_applies_the_right_one_first() {
        let turn = Matrix::from_trs(
            Vec3::ZERO,
            Quat::from_axis_angle(Vec3::Z, FRAC_PI_2),
            Vec3::new(1.0, 1.0, 1.0),
        );
        let shift = Matrix::from_trs(Vec3::X, Quat::IDENTITY, Vec3::new(1.0, 1.0, 1.0));
        // Shift to (2, 0, 0), then turn to (0, 2, 0).
        assert!(close(
            (turn * shift).point(Vec3::X),
            Vec3::new(0.0, 2.0, 0.0)
        ));
        // Turn to (0, 1, 0), then shift to (1, 1, 0).
        assert!(close(
            (shift * turn).point(Vec3::X),
            Vec3::new(1.0, 1.0, 0.0)
        ));
        assert_eq!(Matrix::IDENTITY * shift, shift);
    }
}
