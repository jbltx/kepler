//! Whether a thing stands on a line, for UI in the world that something hides.

use crate::{Shape, Thing};
use kepler_math::Vec3;

impl Thing {
    /// Whether the straight line from `from` to `to` touches the thing, ends included. A line that
    /// starts or ends inside it touches it.
    #[must_use]
    pub fn blocks(&self, from: Vec3, to: Vec3) -> bool {
        // In the space of the thing, where its shape is centred and not turned.
        let inverse = self.at.inverse();
        let (a, b) = (inverse.apply(from), inverse.apply(to));
        match self.shape {
            Shape::Sphere { radius } => distance_to_point(a, b, Vec3::ZERO) <= radius,
            Shape::Box { half } => crosses_box(a, b, half),
            Shape::Capsule { half, radius } => {
                let core = (Vec3::new(0.0, -half, 0.0), Vec3::new(0.0, half, 0.0));
                distance_between(a, b, core.0, core.1) <= radius
            }
        }
    }
}

/// The nearest a point of the line from `a` to `b` gets to `p`.
fn distance_to_point(a: Vec3, b: Vec3, p: Vec3) -> f32 {
    let along = b - a;
    let length = along.length_squared();
    let t = if length > 0.0 {
        ((p - a).dot(along) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a + along * t - p).length()
}

/// The nearest two lines get: from `a` to `b`, and from `c` to `d`. As in Ericson, Real-Time
/// Collision Detection, 5.1.9.
fn distance_between(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> f32 {
    let (u, v, w) = (b - a, d - c, a - c);
    let (uu, vv, uv) = (u.dot(u), v.dot(v), u.dot(v));
    let (uw, vw) = (u.dot(w), v.dot(w));
    // Only a line of no length is a point. A short line that isn't has two ends, and either one
    // may be the nearer: the general case below handles it.
    if uu == 0.0 {
        return distance_to_point(c, d, a);
    }
    if vv == 0.0 {
        return distance_to_point(a, b, c);
    }
    // uu * vv times the square of the sine of the angle between the lines.
    let denominator = uu * vv - uv * uv;
    // Nearly parallel lines: the nearest pair has an end of one line in it. Trying every end, and
    // not one fixed end, gives the same answer whichever way a line runs.
    if denominator <= f32::EPSILON * uu * vv {
        return distance_to_point(c, d, a)
            .min(distance_to_point(c, d, b))
            .min(distance_to_point(a, b, c))
            .min(distance_to_point(a, b, d));
    }
    let mut s = ((uv * vw - vv * uw) / denominator).clamp(0.0, 1.0);
    let mut t = (uv * s + vw) / vv;
    if t < 0.0 {
        t = 0.0;
        s = (-uw / uu).clamp(0.0, 1.0);
    } else if t > 1.0 {
        t = 1.0;
        s = ((uv - uw) / uu).clamp(0.0, 1.0);
    }
    (a + u * s - (c + v * t)).length()
}

/// Whether the line from `a` to `b` crosses a box from `-half` to `half`.
fn crosses_box(a: Vec3, b: Vec3, half: Vec3) -> bool {
    let way = b - a;
    let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
    for (start, step, half) in [
        (a.x, way.x, half.x),
        (a.y, way.y, half.y),
        (a.z, way.z, half.z),
    ] {
        // Only a step of exactly zero is parallel: a tiny one still crosses the face it ends on.
        if step == 0.0 {
            if start.abs() > half {
                return false;
            }
            continue;
        }
        let (t0, t1) = ((-half - start) / step, (half - start) / step);
        enter = enter.max(t0.min(t1));
        leave = leave.min(t0.max(t1));
        if enter > leave {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_math::{Quat, Transform};

    fn thing(shape: Shape, position: Vec3, rotation: Quat) -> Thing {
        Thing {
            shape,
            at: Transform { position, rotation },
            color: [0; 3],
            squares: false,
            material: crate::Material::PLAIN,
            glow: 0.0,
        }
    }

    const EYE: Vec3 = Vec3::new(0.0, 0.0, 10.0);

    #[test]
    fn a_sphere_blocks_only_the_lines_through_it() {
        let ball = thing(Shape::Sphere { radius: 1.0 }, Vec3::ZERO, Quat::IDENTITY);
        assert!(ball.blocks(EYE, Vec3::new(0.0, 0.0, -10.0)));
        assert!(ball.blocks(EYE, Vec3::new(0.9, 0.0, -10.0)));
        assert!(!ball.blocks(EYE, Vec3::new(2.1, 0.0, -10.0)));
        // The line ends before it, or starts inside it.
        assert!(!ball.blocks(EYE, Vec3::new(0.0, 0.0, 1.1)));
        assert!(ball.blocks(Vec3::new(0.0, 0.5, 0.0), EYE));
    }

    #[test]
    fn a_turned_box_blocks_where_its_corners_are() {
        let half = Vec3::new(2.0, 0.5, 0.5);
        let flat = thing(Shape::Box { half }, Vec3::ZERO, Quat::IDENTITY);
        let target = |x| Vec3::new(x, 0.0, -10.0);
        assert!(flat.blocks(EYE, target(3.0)));
        assert!(!flat.blocks(EYE, target(5.0)));
        // Upright now: 4 m high and 1 m wide.
        let upright = Quat::from_axis_angle(Vec3::Z, std::f32::consts::FRAC_PI_2);
        let standing = thing(Shape::Box { half }, Vec3::ZERO, upright);
        assert!(!standing.blocks(EYE, target(3.0)));
        assert!(standing.blocks(EYE, Vec3::new(0.0, 3.0, -10.0)));
        // Along a face, outside it.
        assert!(!flat.blocks(Vec3::new(-9.0, 0.6, 0.0), Vec3::new(9.0, 0.6, 0.0)));
        assert!(flat.blocks(Vec3::new(-9.0, 0.4, 0.0), Vec3::new(9.0, 0.4, 0.0)));
    }

    #[test]
    fn a_capsule_blocks_around_its_axis_and_its_ends() {
        let shape = Shape::Capsule {
            half: 1.0,
            radius: 0.5,
        };
        let body = thing(shape, Vec3::new(0.0, 1.0, 0.0), Quat::IDENTITY);
        let through = |x, y| body.blocks(Vec3::new(x, y, 10.0), Vec3::new(x, y, -10.0));
        assert!(through(0.0, 1.0));
        assert!(through(0.0, 2.4), "the round top");
        assert!(!through(0.0, 2.6));
        assert!(through(0.45, 0.5) && !through(0.55, 0.5));
        // Along the axis, past the top.
        let above = Vec3::new(0.0, 10.0, 0.0);
        assert!(!body.blocks(above, Vec3::new(0.0, 2.6, 0.0)));
        assert!(body.blocks(above, Vec3::new(0.0, 2.4, 0.0)));
    }

    #[test]
    fn a_capsule_blocks_a_line_much_shorter_than_itself() {
        let shape = Shape::Capsule {
            half: 1.0,
            radius: 0.5,
        };
        let body = thing(shape, Vec3::ZERO, Quat::IDENTITY);
        // 0.4 mm long, from just outside the side to just inside it, either way round.
        let (outside, inside) = (Vec3::new(0.5002, 0.0, 0.0), Vec3::new(0.4998, 0.0, 0.0));
        assert!(body.blocks(outside, inside));
        assert!(body.blocks(inside, outside));
        // Both ends outside.
        let further = Vec3::new(0.5006, 0.0, 0.0);
        assert!(!body.blocks(outside, further) && !body.blocks(further, outside));
        // A line of no length is the point itself.
        assert!(body.blocks(inside, inside) && !body.blocks(outside, outside));
    }

    #[test]
    fn a_box_blocks_a_tiny_line_either_way() {
        let cube = thing(
            Shape::Box {
                half: Vec3::new(0.5, 0.5, 0.5),
            },
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        // From just outside to the face, a step of a few 1e-8 m.
        let (outside, face) = (Vec3::new(0.500_000_06, 0.0, 0.0), Vec3::new(0.5, 0.0, 0.0));
        assert!(cube.blocks(outside, face));
        assert!(cube.blocks(face, outside));
        // Both ends outside.
        let further = Vec3::new(0.500_000_1, 0.0, 0.0);
        assert!(!cube.blocks(outside, further) && !cube.blocks(further, outside));
    }

    #[test]
    fn a_capsule_blocks_a_nearly_parallel_line_either_way() {
        let shape = Shape::Capsule {
            half: 1.0,
            radius: 0.5,
        };
        let body = thing(shape, Vec3::ZERO, Quat::IDENTITY);
        // Along the side, from just outside it to just inside it.
        let (outside, inside) = (
            Vec3::new(0.500_05, -0.5, 0.0),
            Vec3::new(0.499_95, 0.5, 0.0),
        );
        assert!(body.blocks(outside, inside));
        assert!(body.blocks(inside, outside));
        // Along the side, all of it outside.
        let (low, high) = (Vec3::new(0.5002, -0.5, 0.0), Vec3::new(0.5001, 0.5, 0.0));
        assert!(!body.blocks(low, high) && !body.blocks(high, low));
    }

    #[test]
    fn a_capsule_of_no_length_is_a_ball() {
        let shape = Shape::Capsule {
            half: 0.0,
            radius: 0.5,
        };
        let ball = thing(shape, Vec3::ZERO, Quat::IDENTITY);
        assert!(ball.blocks(EYE, Vec3::new(0.4, 0.0, -10.0)));
        assert!(!ball.blocks(EYE, Vec3::new(1.1, 0.0, -10.0)));
    }

    #[test]
    fn a_capsule_blocks_the_same_at_any_scale() {
        for scale in [1.0, 1e-2, 1e-3] {
            let shape = Shape::Capsule {
                half: scale,
                radius: 0.5 * scale,
            };
            let body = thing(shape, Vec3::ZERO, Quat::IDENTITY);
            let line = |x: f32, y: f32, z: f32| {
                body.blocks(Vec3::new(x, y, z) * scale, Vec3::new(x, y, -z) * scale)
            };
            // Short lines through the middle, the side and the round top, and beside it.
            assert!(line(0.0, 0.0, 2.0), "the middle at {scale}");
            assert!(line(0.45, 0.5, 2.0), "the side at {scale}");
            assert!(line(0.0, 1.4, 2.0), "the top at {scale}");
            assert!(!line(0.55, 0.5, 2.0), "beside at {scale}");
            // Along the axis, as in metres.
            let above = Vec3::new(0.0, 10.0, 0.0) * scale;
            assert!(
                body.blocks(above, Vec3::new(0.0, 1.4, 0.0) * scale),
                "{scale}"
            );
            assert!(
                !body.blocks(above, Vec3::new(0.0, 1.6, 0.0) * scale),
                "{scale}"
            );
        }
    }
}
