//! How the table of [`LTC`](super::LTC) is made: for each roughness and view, the linearly
//! transformed cosine nearest to GGX, as Heitz, Dupuy, Hill and Neubelt fit it (2016). Only the
//! tests need it: they check the table against it, and `make_the_table` prints the table again.

use crate::brdf::alpha;

pub(super) type V3 = [f64; 3];
/// Row after row.
pub(super) type M3 = [[f64; 3]; 3];

pub(super) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn normalize(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    a.map(|c| c / l)
}

pub(super) fn apply(m: &M3, v: V3) -> V3 {
    std::array::from_fn(|r| dot(m[r], v))
}

pub(super) fn det(m: &M3) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

pub(super) fn inverse(m: &M3) -> M3 {
    let d = det(m);
    let c =
        |r0: usize, c0: usize, r1: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
    [
        [c(1, 1, 2, 2) / d, -c(0, 1, 2, 2) / d, c(0, 1, 1, 2) / d],
        [-c(1, 0, 2, 2) / d, c(0, 0, 2, 2) / d, -c(0, 0, 1, 2) / d],
        [c(1, 0, 2, 1) / d, -c(0, 0, 2, 1) / d, c(0, 0, 1, 1) / d],
    ]
}

/// The shine of GGX times n·l with a Fresnel of 1, seen along `v`, in the frame of the normal:
/// its value toward `l`, and how likely sampling by the facets makes `l`.
pub(super) fn shine(a: f64, v: V3, l: V3) -> (f64, f64) {
    if l[2] <= 0.0 {
        return (0.0, 0.0);
    }
    let h = normalize([v[0] + l[0], v[1] + l[1], v[2] + l[2]]);
    let (nh, vh, nv, nl) = (h[2], dot(v, h).max(0.0), v[2].max(1e-4), l[2]);
    let a2 = a * a;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    let distribution = a2 / (std::f64::consts::PI * d * d);
    let lv = nl * (nv * nv * (1.0 - a2) + a2).sqrt();
    let ll = nv * (nl * nl * (1.0 - a2) + a2).sqrt();
    let visibility = 0.5 / (lv + ll);
    let pdf = distribution * nh / (4.0 * vh.max(1e-12));
    (distribution * visibility * nl, pdf)
}

/// A way that facets of GGX of `a` reflect `v` into, from two numbers between 0 and 1.
fn sample_shine(a: f64, v: V3, u1: f64, u2: f64) -> V3 {
    let cos2 = (1.0 - u1) / (1.0 + (a * a - 1.0) * u1);
    let (cos, sin) = (cos2.sqrt(), (1.0 - cos2).max(0.0).sqrt());
    let phi = std::f64::consts::TAU * u2;
    let h = [sin * phi.cos(), sin * phi.sin(), cos];
    let vh = dot(v, h);
    std::array::from_fn(|i| 2.0 * vh * h[i] - v[i])
}

/// A cosine shaped by `m`: its value toward `l`, of total 1.
pub(super) fn cosine(m_inverse: &M3, det_inverse: f64, l: V3) -> f64 {
    let o = apply(m_inverse, l);
    let length2 = dot(o, o);
    let length = length2.sqrt();
    let cos = o[2] / length;
    if cos <= 0.0 {
        return 0.0;
    }
    cos / std::f64::consts::PI * det_inverse.abs() / (length2 * length)
}

const SAMPLES: usize = 32;

/// A lobe of GGX: its roughness and the way to the eye.
#[derive(Clone, Copy)]
pub(super) struct Lobe {
    pub a: f64,
    pub v: V3,
    /// Its integral: what it gives back of white light.
    pub norm: f64,
    /// The way it reflects most on average.
    pub average: V3,
}

impl Lobe {
    pub fn new(roughness: f32, nv: f64) -> Self {
        let a = f64::from(alpha(roughness));
        let nv = nv.clamp(1e-4, 1.0);
        let v = [(1.0 - nv * nv).sqrt(), 0.0, nv];
        let (mut norm, mut sum) = (0.0, [0.0; 3]);
        let n = 4 * SAMPLES;
        for j in 0..n {
            for i in 0..n {
                let u1 = (i as f64 + 0.5) / n as f64;
                let u2 = (j as f64 + 0.5) / n as f64;
                let l = sample_shine(a, v, u1, u2);
                let (value, pdf) = shine(a, v, l);
                if pdf > 0.0 {
                    norm += value / pdf;
                    for k in 0..3 {
                        sum[k] += value / pdf * l[k];
                    }
                }
            }
        }
        // Along the normal, a lobe has no side: it is round.
        sum[1] = 0.0;
        let average = if nv >= 1.0 {
            [0.0, 0.0, 1.0]
        } else {
            normalize(sum)
        };
        Self {
            a,
            v,
            norm: norm / (n * n) as f64,
            average,
        }
    }

    /// The matrix of the parameters: a cosine scaled by `m11` across the plane of the eye and
    /// `m22` along it, skewed by `m13`, then turned toward the average way.
    pub fn matrix(&self, [m11, m22, m13]: V3) -> M3 {
        let z = self.average;
        let x = [z[2], 0.0, -z[0]];
        let y = [0.0, 1.0, 0.0];
        let local = [[m11, 0.0, m13], [0.0, m22, 0.0], [0.0, 0.0, 1.0]];
        // [x y z] times local.
        std::array::from_fn(|r| {
            std::array::from_fn(|c| x[r] * local[0][c] + y[r] * local[1][c] + z[r] * local[2][c])
        })
    }

    /// How far the cosine of `m` lies from the lobe: Heitz et al.'s error, cubed differences
    /// over samples of both, weighed by both.
    pub fn error(&self, m: &M3) -> f64 {
        let mi = inverse(m);
        let di = det(&mi);
        let mut error = 0.0;
        for j in 0..SAMPLES {
            for i in 0..SAMPLES {
                let u1 = (i as f64 + 0.5) / SAMPLES as f64;
                let u2 = (j as f64 + 0.5) / SAMPLES as f64;
                // From the cosine.
                let r = u1.sqrt();
                let phi = std::f64::consts::TAU * u2;
                let o = [r * phi.cos(), r * phi.sin(), (1.0 - u1).sqrt()];
                for l in [normalize(apply(m, o)), sample_shine(self.a, self.v, u1, u2)] {
                    let (value, pdf) = shine(self.a, self.v, l);
                    let fitted = cosine(&mi, di, l);
                    let e = (value - self.norm * fitted).abs();
                    let weight = fitted + pdf;
                    if weight > 0.0 {
                        error += e * e * e / weight;
                    }
                }
            }
        }
        error / (SAMPLES * SAMPLES) as f64
    }

    /// The parameters nearest to the lobe from `start`. Round lobes, seen along the normal, keep
    /// `m11 = m22` and no skew.
    pub fn fit(&self, start: V3) -> V3 {
        let round = self.v[2] >= 1.0;
        let clean = |p: V3| -> V3 {
            let m11 = p[0].abs().max(1e-5);
            if round {
                [m11, m11, 0.0]
            } else {
                [m11, p[1].abs().max(1e-5), p[2]]
            }
        };
        let cost = |p: V3| self.error(&self.matrix(clean(p)));
        clean(nelder_mead(start, 0.05, &cost))
    }
}

/// The least of `f` near `start`, by the simplex of Nelder and Mead.
fn nelder_mead(start: V3, step: f64, f: &dyn Fn(V3) -> f64) -> V3 {
    let mut points: Vec<(V3, f64)> = (0..4)
        .map(|i| {
            let mut p = start;
            if i > 0 {
                p[i - 1] += step;
            }
            (p, f(p))
        })
        .collect();
    let along = |a: V3, b: V3, t: f64| -> V3 { std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t) };
    for _ in 0..200 {
        points.sort_by(|a, b| a.1.total_cmp(&b.1));
        let (best, worst) = (points[0].1, points[3].1);
        if (worst - best).abs() <= 1e-6 * best.abs() + 1e-14 {
            break;
        }
        let middle: V3 = std::array::from_fn(|k| (0..3).map(|i| points[i].0[k]).sum::<f64>() / 3.0);
        let reflected = along(middle, points[3].0, -1.0);
        let fr = f(reflected);
        if fr < points[0].1 {
            let expanded = along(middle, points[3].0, -2.0);
            let fe = f(expanded);
            points[3] = if fe < fr {
                (expanded, fe)
            } else {
                (reflected, fr)
            };
        } else if fr < points[2].1 {
            points[3] = (reflected, fr);
        } else {
            let (toward, ft) = if fr < points[3].1 {
                (reflected, fr)
            } else {
                points[3]
            };
            let contracted = along(middle, toward, 0.5);
            let fc = f(contracted);
            if fc < ft {
                points[3] = (contracted, fc);
            } else {
                let best = points[0].0;
                for p in &mut points[1..] {
                    p.0 = along(best, p.0, 0.5);
                    p.1 = f(p.0);
                }
            }
        }
    }
    points.sort_by(|a, b| a.1.total_cmp(&b.1));
    points[0].0
}

/// Roughness and n·v at row `r` and column `c` of a table `side` on a side: rows of roughness,
/// columns of `sqrt(1 - n·v)`, which gives the flat views more columns.
pub(super) fn place(r: usize, c: usize, side: usize) -> (f32, f64) {
    let last = (side - 1) as f64;
    let x = c as f64 / last;
    #[allow(clippy::cast_possible_truncation)]
    let roughness = (r as f64 / last) as f32;
    // Heitz et al. stop just short of a flat view, where the lobe has no average way.
    #[allow(clippy::approx_constant)]
    let flattest = 1.5707f64.cos();
    (roughness, (1.0 - x * x).max(flattest))
}

/// The inverse of the matrix of the parameters, over its middle, as the table keeps it: the
/// four numbers that aren't 0 or 1, `[m00, m02, m20, m22]`.
pub(super) fn stored(lobe: &Lobe, p: V3) -> [f32; 4] {
    let mi = inverse(&lobe.matrix(p));
    let s = mi[1][1];
    #[allow(clippy::cast_possible_truncation)]
    [mi[0][0] / s, mi[0][2] / s, mi[2][0] / s, mi[2][2] / s].map(|x| x as f32)
}

/// The whole table, from the roughest row down, each fit starting from its neighbour's.
pub(super) fn table(side: usize) -> Vec<Vec<[f32; 4]>> {
    let mut params = vec![vec![[0.0; 3]; side]; side];
    let mut out = vec![vec![[0.0; 4]; side]; side];
    for r in (0..side).rev() {
        for c in 0..side {
            let (roughness, nv) = place(r, c, side);
            let lobe = Lobe::new(roughness, nv);
            let start = if c > 0 {
                params[r][c - 1]
            } else if r + 1 < side {
                params[r + 1][0]
            } else {
                [1.0, 1.0, 0.0]
            };
            params[r][c] = lobe.fit(start);
            out[r][c] = stored(&lobe, params[r][c]);
        }
    }
    out
}
