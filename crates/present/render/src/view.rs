use kepler_math::Vec3;

/// By columns, as shaders want it.
pub(crate) type Matrix = [[f32; 4]; 4];

pub(crate) const NEAR: f32 = 0.1;
pub(crate) const FAR: f32 = 1000.0;

/// Where the picture is taken from, and its light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub eye: Vec3,
    pub target: Vec3,
    /// Between two opposite edges of the picture, in radians. It's for the shorter way across, so
    /// what fits into a square picture fits into any other.
    pub angle: f32,
    /// Points from the ground towards the sun.
    pub to_sun: Vec3,
    /// Things cast shadows up to this far from the target. Less gives sharper shadows.
    pub shadows: f32,
    /// How far one can see before all fades into the sky.
    pub sight: f32,
}

impl View {
    /// From the world to the picture. `aspect` is its width divided by its height.
    #[must_use]
    pub fn matrix(&self, aspect: f32) -> [[f32; 4]; 4] {
        let (right, up, back) = axes(self.eye - self.target);
        let zoom = aspect.min(1.0) / (self.angle * 0.5).tan();
        let depth = FAR / (NEAR - FAR);
        rows([
            row(right, self.eye, zoom / aspect, 0.0),
            row(up, self.eye, zoom, 0.0),
            row(back, self.eye, depth, depth * NEAR),
            row(back, self.eye, -1.0, 0.0),
        ])
    }

    /// Where a point of the picture lies in the world: the direction from the eye, of length one.
    /// `x` and `y` go from -1 to 1, to the right and up.
    #[must_use]
    pub fn ray(&self, aspect: f32, x: f32, y: f32) -> Vec3 {
        let (right, up, back) = axes(self.eye - self.target);
        let zoom = aspect.min(1.0) / (self.angle * 0.5).tan();
        let way = right * (x * aspect / zoom) + up * (y / zoom) - back;
        way.normalized().unwrap_or(-back)
    }

    /// Right, up and back, of length one, and the half width and height of the picture at a
    /// depth of one metre.
    pub(crate) fn frame(&self, aspect: f32) -> ((Vec3, Vec3, Vec3), [f32; 2]) {
        let zoom = aspect.min(1.0) / (self.angle * 0.5).tan();
        (axes(self.eye - self.target), [aspect / zoom, 1.0 / zoom])
    }

    /// From the world to the eye's own space, in metres: x to the right, y up and z back, so that
    /// what one sees has a negative z.
    pub(crate) fn eye_matrix(&self) -> Matrix {
        let (right, up, back) = axes(self.eye - self.target);
        rows([
            row(right, self.eye, 1.0, 0.0),
            row(up, self.eye, 1.0, 0.0),
            row(back, self.eye, 1.0, 0.0),
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    /// From the world to the shadow map. The sun is so far away that its rays are parallel.
    pub(crate) fn sun_matrix(&self) -> Matrix {
        let (right, up, back) = axes(self.to_sun);
        let reach = self.shadows;
        rows([
            row(right, self.target, 1.0 / reach, 0.0),
            row(up, self.target, 1.0 / reach, 0.0),
            row(back, self.target, -0.25 / reach, 0.5),
            [0.0, 0.0, 0.0, 1.0],
        ])
    }
}

/// Right, up and ahead for each face of a cube texture, in its order: +X, -X, +Y, -Y, +Z, -Z.
/// Right is where its first coordinate grows, up where its second shrinks, as WebGPU, Vulkan and
/// Direct3D have them. Right × up is ahead, not back: a cube is seen from inside, so each face is
/// a mirrored picture.
pub(crate) const FACES: [[Vec3; 3]; 6] = [
    [Vec3::new(0.0, 0.0, -1.0), Vec3::Y, Vec3::X],
    [Vec3::Z, Vec3::Y, Vec3::new(-1.0, 0.0, 0.0)],
    [Vec3::X, Vec3::new(0.0, 0.0, -1.0), Vec3::Y],
    [Vec3::X, Vec3::Z, Vec3::new(0.0, -1.0, 0.0)],
    [Vec3::X, Vec3::Y, Vec3::Z],
    [
        Vec3::new(-1.0, 0.0, 0.0),
        Vec3::Y,
        Vec3::new(0.0, 0.0, -1.0),
    ],
];

/// From the world to face `face` of a cube seen from `at`, 90 degrees across. Its triangles turn
/// the other way, see [`FACES`].
pub(crate) fn face_matrix(at: Vec3, face: usize) -> Matrix {
    let [right, up, ahead] = FACES[face];
    let back = -ahead;
    let depth = FAR / (NEAR - FAR);
    rows([
        row(right, at, 1.0, 0.0),
        row(up, at, 1.0, 0.0),
        row(back, at, depth, depth * NEAR),
        row(back, at, -1.0, 0.0),
    ])
}

/// Right, up and back for somebody who looks along `-back`.
fn axes(back: Vec3) -> (Vec3, Vec3, Vec3) {
    let back = back.normalized().unwrap_or(Vec3::Z);
    // Straight up or down, any direction is right.
    let right = Vec3::Y.cross(back).normalized().unwrap_or(Vec3::X);
    (right, back.cross(right), back)
}

/// How far a point is from `origin` along `axis`, times `scale`, plus `offset`.
fn row(axis: Vec3, origin: Vec3, scale: f32, offset: f32) -> [f32; 4] {
    let a = axis * scale;
    [a.x, a.y, a.z, offset - a.dot(origin)]
}

fn rows(rows: [[f32; 4]; 4]) -> Matrix {
    std::array::from_fn(|column| rows.map(|row| row[column]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: View = View {
        eye: Vec3::new(0.0, 0.0, 10.0),
        target: Vec3::ZERO,
        angle: std::f32::consts::FRAC_PI_2,
        to_sun: Vec3::Y,
        shadows: 5.0,
        sight: 100.0,
    };

    /// Where a point lands in the picture: x, y and depth.
    fn project(m: Matrix, p: Vec3) -> [f32; 3] {
        let p = [p.x, p.y, p.z, 1.0];
        let out: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| m[c][r] * p[c]).sum());
        [out[0] / out[3], out[1] / out[3], out[2] / out[3]]
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4)
    }

    #[test]
    fn the_picture_has_right_on_the_right_and_near_before_far() {
        let m = VIEW.matrix(2.0);
        // At 90 degrees and 10 m away, the picture is 20 m high and 40 m wide.
        let [x, y, middle] = project(m, Vec3::new(20.0, 10.0, 0.0));
        assert!((x - 1.0).abs() < 1e-4 && (y - 1.0).abs() < 1e-4, "{x} {y}");
        assert!(close(project(m, Vec3::Z * (10.0 - NEAR)), [0.0, 0.0, 0.0]));
        assert!(close(project(m, Vec3::Z * (10.0 - FAR)), [0.0, 0.0, 1.0]));
        assert!((0.0..1.0).contains(&middle));
        // A picture that is higher than wide: now it's 20 m wide and 40 m high.
        let [x, y, _] = project(VIEW.matrix(0.5), Vec3::new(10.0, 20.0, 0.0));
        assert!((x - 1.0).abs() < 1e-4 && (y - 1.0).abs() < 1e-4, "{x} {y}");
    }

    #[test]
    fn a_ray_meets_what_the_picture_shows_there() {
        let view = View {
            eye: Vec3::new(3.0, 5.0, 8.0),
            ..VIEW
        };
        for aspect in [0.5, 1.0, 2.0] {
            for (x, y) in [(0.0, 0.0), (0.9, 0.2), (-0.4, -0.8)] {
                let there = view.eye + view.ray(aspect, x, y) * 7.0;
                let [px, py, _] = project(view.matrix(aspect), there);
                assert!((px - x).abs() < 1e-4 && (py - y).abs() < 1e-4, "{px} {py}");
            }
        }
    }

    /// The eye's space is the picture's before the projection: what lands on the right edge is
    /// as far to the right as it is deep, times the half width at one metre.
    #[test]
    fn the_eye_matrix_has_the_axes_of_the_picture() {
        let view = View {
            eye: Vec3::new(3.0, 5.0, 8.0),
            ..VIEW
        };
        let m = view.eye_matrix();
        for aspect in [0.5, 2.0] {
            let (_, [width, height]) = view.frame(aspect);
            let there = view.eye + view.ray(aspect, 1.0, -1.0) * 7.0;
            let [x, y, z] = project(m, there);
            assert!(z < 0.0, "ahead is negative");
            assert!((x / -z - width).abs() < 1e-4, "{x} {z} {width}");
            assert!((y / -z + height).abs() < 1e-4, "{y} {z} {height}");
        }
        assert!(close(project(m, view.eye), [0.0; 3]));
    }

    /// Each face shows the quarter of the world ahead of it, and its corners meet those of its
    /// neighbours.
    #[test]
    fn the_faces_of_a_cube_see_where_a_cube_texture_looks() {
        let at = Vec3::new(1.0, 2.0, 3.0);
        for (face, [right, up, ahead]) in FACES.iter().enumerate() {
            let m = face_matrix(at, face);
            let [x, y, depth] = project(m, at + *ahead * 5.0);
            assert!(x.abs() < 1e-5 && y.abs() < 1e-5 && (0.0..1.0).contains(&depth));
            let [x, y, _] = project(m, at + (*ahead + *right + *up) * 5.0);
            assert!(
                (x - 1.0).abs() < 1e-4 && (y - 1.0).abs() < 1e-4,
                "{face}: {x} {y}"
            );
            assert_eq!(right.cross(*up), *ahead, "{face}: mirrored");
        }
    }

    #[test]
    fn the_sun_sees_what_is_above_first() {
        // Straight above, where up and back are the same line.
        let m = VIEW.sun_matrix();
        let depth = |y| project(m, Vec3::Y * y)[2];
        assert!(depth(4.0) < depth(0.0) && depth(0.0) < depth(-4.0));
        let edge = project(m, Vec3::X * 5.0);
        assert!((edge[0].abs() - 1.0).abs() < 1e-4 || (edge[1].abs() - 1.0).abs() < 1e-4);
    }
}
