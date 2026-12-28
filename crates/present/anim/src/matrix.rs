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

    /// Without the move. For a normal, see [`Matrix::normal`].
    #[must_use]
    pub fn vector(&self, v: Vec3) -> Vec3 {
        let m = &self.0;
        Vec3::new(
            m[0] * v.x + m[4] * v.y + m[8] * v.z,
            m[1] * v.x + m[5] * v.y + m[9] * v.z,
            m[2] * v.x + m[6] * v.y + m[10] * v.z,
        )
    }

    /// A normal moved with the surface, by the inverse transpose, so that it stays square to the
    /// surface under a scale that differs by axis. Not length one.
    ///
    /// The inverse transpose is the cofactor matrix over the determinant. Only the sign of the
    /// determinant matters here, so this needs no division, and a flat matrix gives zero.
    #[must_use]
    pub fn normal(&self, n: Vec3) -> Vec3 {
        let m = &self.0;
        // The columns of the upper 3 by 3.
        let (a, b, c) = (
            Vec3::new(m[0], m[1], m[2]),
            Vec3::new(m[4], m[5], m[6]),
            Vec3::new(m[8], m[9], m[10]),
        );
        // The rows of the inverse are these crosses over the determinant, so its transpose has
        // them as columns.
        let (bc, ca, ab) = (b.cross(c), c.cross(a), a.cross(b));
        let moved = bc * n.x + ca * n.y + ab * n.z;
        // A mirror turns the surface inside out, and the cofactors with it.
        if a.dot(bc) < 0.0 { -moved } else { moved }
    }

    /// The inverse of a matrix that scales, rotates and moves, by cofactors. `None` if it is flat.
    #[must_use]
    pub fn inverse(&self) -> Option<Self> {
        let m = &self.0;
        let (a, b, c) = (
            Vec3::new(m[0], m[1], m[2]),
            Vec3::new(m[4], m[5], m[6]),
            Vec3::new(m[8], m[9], m[10]),
        );
        let det = a.dot(b.cross(c));
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        // The rows of the inverse of the upper 3 by 3.
        let (r0, r1, r2) = (b.cross(c) / det, c.cross(a) / det, a.cross(b) / det);
        let t = Vec3::new(m[12], m[13], m[14]);
        Some(Self([
            r0.x,
            r1.x,
            r2.x,
            0.0,
            r0.y,
            r1.y,
            r2.y,
            0.0,
            r0.z,
            r1.z,
            r2.z,
            0.0,
            -r0.dot(t),
            -r1.dot(t),
            -r2.dot(t),
            1.0,
        ]))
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
    fn a_normal_stays_square_to_a_surface_scaled_unevenly() {
        let r = Quat::from_axis_angle(Vec3::Z, 0.3);
        let m = Matrix::from_trs(Vec3::new(5.0, 0.0, 0.0), r, Vec3::new(1.0, 4.0, 1.0));
        // A slope with its normal: both edges are square to it.
        let (u, v) = (Vec3::new(1.0, -1.0, 0.0), Vec3::Z);
        let n = Vec3::new(1.0, 1.0, 0.0);
        let moved = m.normal(n);
        for edge in [m.vector(u), m.vector(v)] {
            assert!(moved.dot(edge).abs() < 1e-5, "{moved:?} {edge:?}");
        }
        // A mirror moves the normal as it moves the surface.
        let mirror = Matrix::from_trs(Vec3::ZERO, Quat::IDENTITY, Vec3::new(-1.0, 1.0, 1.0));
        assert!(close(mirror.normal(Vec3::X), Vec3::new(-1.0, 0.0, 0.0)));
        assert!(close(mirror.normal(Vec3::Y), Vec3::Y));
    }

    #[test]
    fn an_inverse_undoes_a_scale_a_turn_and_a_move() {
        let r = Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0), 0.7);
        let m = Matrix::from_trs(Vec3::new(1.0, -2.0, 3.0), r, Vec3::new(2.0, 0.5, 3.0));
        let inverse = m.inverse().unwrap();
        let p = Vec3::new(0.3, 4.0, -1.0);
        assert!(close(inverse.point(m.point(p)), p));
        assert!(close(m.point(inverse.point(p)), p));
        let flat = Matrix::from_trs(Vec3::X, r, Vec3::new(1.0, 0.0, 1.0));
        assert_eq!(flat.inverse(), None);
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
