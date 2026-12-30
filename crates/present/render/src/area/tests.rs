use super::fit::{Lobe, place, stored, table};
use super::*;

/// The table as Rust, `side` on a side: each row a line of cells.
fn table_text(side: usize) -> String {
    let mut out = String::new();
    for row in table(side) {
        let cells: Vec<String> = row
            .iter()
            .map(|c| format!("[{:?}, {:?}, {:?}, {:?}]", c[0], c[1], c[2], c[3]))
            .collect();
        out.push_str("    [");
        out.push_str(&cells.join(", "));
        out.push_str("],\n");
    }
    out
}

/// Prints [`LTC`] again. It takes ten seconds in release:
/// `cargo test --release -p kepler-render --lib make_the_table -- --ignored --nocapture`.
#[test]
#[ignore = "prints the table, for when the fit changes"]
fn make_the_table() {
    println!("{}", table_text(LTC_SIDE));
}

/// A table of 2 × 2, from the roughest row down as the large one: its corners are those of
/// [`LTC`] where the lobe is wide, and every cell is a finite matrix that can be inverted.
#[test]
fn a_small_table_has_the_corners_of_the_large_one() {
    let text = table_text(2);
    assert_eq!(text.lines().count(), 2);
    let small = table(2);
    let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-2);
    assert!(near(small[1][0], LTC[LTC_SIDE - 1][0]), "{:?}", small[1][0]);
    for cell in small.iter().flatten() {
        let [m00, m02, m20, m22] = *cell;
        assert!(cell.iter().all(|x| x.is_finite()), "{cell:?}");
        assert!((m00 * m22 - m02 * m20).abs() > 1e-9, "{cell:?}");
    }
}

use crate::brdf::{self, Surface};
use crate::light::Lamp;
use crate::{Beam, Light};

/// Numbers from 0 to 1 that look random, the same on each run.
struct Random(u64);

impl Random {
    #[allow(clippy::cast_precision_loss)] // 24 bits.
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.next()
    }

    fn way(&mut self) -> Vec3 {
        loop {
            let v = Vec3::new(
                self.between(-1.0, 1.0),
                self.between(-1.0, 1.0),
                self.between(-1.0, 1.0),
            );
            if v.length_squared() > 0.01 && v.length_squared() <= 1.0 {
                return v.normalized().unwrap();
            }
        }
    }
}

fn v3(a: [f32; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

/// A white light of strength 1 that reaches far.
fn light(beam: Beam) -> Light {
    Light {
        at: Vec3::new(0.3, 2.0, -0.4),
        color: [255; 3],
        strength: 1.0,
        reach: 1000.0,
        beam,
        shadows: false,
        cookie: None,
    }
}

/// Where a ray from `from` along `way` meets the light, and the cosine there between the light's
/// normal and the way back, if it is lit on that side.
fn hit(l: &Lamp, from: Vec3, way: Vec3) -> Option<(f32, f32)> {
    let (at, toward, across, up) = (v3(l.at), v3(l.toward), v3(l.across), v3(l.up));
    match l.shape {
        RECTANGLE | DISC => {
            let facing = -way.dot(toward);
            if facing <= 0.0 {
                return None;
            }
            let t = (at - from).dot(toward) / way.dot(toward);
            if t <= 0.0 {
                return None;
            }
            let q = from + way * t - at;
            let (x, y) = (
                q.dot(across) / across.length_squared(),
                q.dot(up) / up.length_squared(),
            );
            let inside = if l.shape == RECTANGLE {
                x.abs() <= 1.0 && y.abs() <= 1.0
            } else {
                x * x + y * y <= 1.0
            };
            inside.then_some((t, facing))
        }
        _ => {
            // A cylinder along `across`, of `radius`, between its ends.
            let along = across.normalized().unwrap();
            let o = from - at;
            let (o_across, w_across) = (o - along * o.dot(along), way - along * way.dot(along));
            let a = w_across.length_squared();
            let b = 2.0 * o_across.dot(w_across);
            let c = o_across.length_squared() - l.radius * l.radius;
            let disc = b * b - 4.0 * a * c;
            if a <= 0.0 || disc < 0.0 {
                return None;
            }
            let t = (-b - disc.sqrt()) / (2.0 * a);
            if t <= 0.0 {
                return None;
            }
            let q = o + way * t;
            if q.dot(along).abs() > across.length() {
                return None;
            }
            let normal = (q - along * q.dot(along)).normalized().unwrap();
            Some((t, -way.dot(normal)))
        }
    }
}

/// Points on the light and their share of its area, its normal there, in a grid of `n` × `n`.
fn samples(l: &Lamp, n: usize) -> Vec<(Vec3, f32, Vec3)> {
    let (at, toward, across, up) = (v3(l.at), v3(l.toward), v3(l.across), v3(l.up));
    let mut out = vec![];
    for i in 0..n {
        for j in 0..n {
            #[allow(clippy::cast_precision_loss)] // Small numbers.
            let (u, w) = ((i as f32 + 0.5) / n as f32, (j as f32 + 0.5) / n as f32);
            #[allow(clippy::cast_precision_loss)] // Small numbers.
            let cells = (n * n) as f32;
            match l.shape {
                RECTANGLE => {
                    let area = 4.0 * across.length() * up.length();
                    let q = at + across * (2.0 * u - 1.0) + up * (2.0 * w - 1.0);
                    out.push((q, area / cells, toward));
                }
                DISC => {
                    // Rings of the same area.
                    let r = u.sqrt();
                    let a = w * 2.0 * PI;
                    let q = at + (across * a.cos() + up * a.sin()) * r;
                    out.push((q, PI * l.radius * l.radius / cells, toward));
                }
                _ => {
                    let along = across.normalized().unwrap();
                    let (e1, e2, _) = crate::view::axes(along);
                    let a = w * 2.0 * PI;
                    let normal = e1 * a.cos() + e2 * a.sin();
                    let q = at + across * (2.0 * u - 1.0) + normal * l.radius;
                    let area = 2.0 * PI * l.radius * 2.0 * across.length();
                    out.push((q, area / cells, normal));
                }
            }
        }
    }
    out
}

/// What light `l` gives `s` at `x` seen from `v`, by many samples: the diffuse light over points
/// of the light, and the shine over rays that GGX sends, so that a sharp shine is sampled well.
fn reference(l: &Lamp, s: &Surface, v: Vec3, x: Vec3) -> [f64; 3] {
    let n = s.normal;
    let nv = n.dot(v).max(1e-4);
    let mut out = [0.0f64; 3];
    // The diffuse light.
    for (q, area, normal) in samples(l, 256) {
        let way = q - x;
        let d2 = way.length_squared();
        let to_light = way / d2.sqrt();
        let (nl, emits) = (n.dot(to_light), -to_light.dot(normal));
        if nl <= 0.0 || emits <= 0.0 {
            continue;
        }
        let entered = brdf::diffuse(s.roughness, nv, nl) * (1.0 - s.metalness) / PI * nl;
        for (o, c) in out.iter_mut().zip(s.color) {
            *o += f64::from(entered * c * emits * area / d2);
        }
    }
    // The shine, by rays.
    let (side, across) = {
        let side = (v - n * n.dot(v))
            .normalized()
            .unwrap_or_else(|| crate::view::axes(n).0);
        (side, n.cross(side))
    };
    let a = brdf::alpha(s.roughness);
    let f0 = brdf::reflectance(s);
    let (up, around) = (768u32, 256u32);
    for i in 0..up {
        let u = (f64::from(i) + 0.5) / f64::from(up);
        let cos2 = (1.0 - u) / (1.0 + (f64::from(a * a) - 1.0) * u);
        #[allow(clippy::cast_possible_truncation)]
        let nh = cos2.sqrt() as f32;
        let sin = (1.0 - nh * nh).max(0.0).sqrt();
        for j in 0..around {
            #[allow(clippy::cast_precision_loss)]
            let phi = (j as f32 + 0.5) / around as f32 * 2.0 * PI;
            let h = side * (sin * phi.cos()) + across * (sin * phi.sin()) + n * nh;
            let vh = v.dot(h);
            let l_way = h * (2.0 * vh) - v;
            let nl = l_way.dot(n);
            if nl <= 0.0 || vh <= 0.0 || hit(l, x, l_way).is_none() {
                continue;
            }
            let weight = brdf::visibility(a, nv, nl) * 4.0 * nl * vh / nh;
            for (o, f0) in out.iter_mut().zip(f0) {
                *o += f64::from(brdf::fresnel(f0, vh) * weight) / f64::from(up * around);
            }
        }
    }
    let radiance = l.color.map(f64::from);
    let fade = f64::from(fade(l, x));
    std::array::from_fn(|i| out[i] * radiance[i] * fade)
}

/// The light that arrives at `x` facing `normal`, over π, by samples: what a white matt surface
/// would give back. Errors are measured against it, or against the light given back if more.
fn arriving(l: &Lamp, x: Vec3, normal: Vec3) -> f64 {
    let mut sum = 0.0;
    for (q, area, emitter) in samples(l, 128) {
        let way = q - x;
        let d2 = way.length_squared();
        let to_light = way / d2.sqrt();
        let (nl, emits) = (normal.dot(to_light), -to_light.dot(emitter));
        if nl > 0.0 && emits > 0.0 {
            sum += f64::from(nl * emits * area / d2 / PI);
        }
    }
    sum * 3.0 * f64::from(l.color[0]) * f64::from(fade(l, x))
}

fn rectangle() -> Beam {
    Beam::Rectangle {
        toward: Vec3::new(0.2, -1.0, 0.1),
        across: Vec3::new(1.0, 0.0, 0.3),
        size: [1.2, 0.5],
        visible: false,
    }
}

fn disc() -> Beam {
    Beam::Disc {
        toward: Vec3::new(-0.3, -1.0, 0.2),
        radius: 0.4,
        visible: false,
    }
}

fn tube() -> Beam {
    Beam::Tube {
        along: Vec3::new(1.0, 0.1, 0.4),
        length: 1.5,
        radius: 0.05,
        visible: false,
    }
}

/// A point below light `l` that it lights, a normal and a way to the eye there.
fn case(l: &Lamp, random: &mut Random) -> (Vec3, Vec3, Vec3) {
    loop {
        let x = v3(l.at)
            + Vec3::new(
                random.between(-3.0, 3.0),
                random.between(-3.0, -0.3),
                random.between(-3.0, 3.0),
            );
        let to_light = (v3(l.at) - x).normalized().unwrap();
        let normal = (to_light + random.way() * 0.9).normalized().unwrap();
        let v = (normal + random.way() * 0.95).normalized().unwrap();
        if normal.dot(v) > 0.05 && shade(l, &surface(normal, 0.5, 0.0), v, x) != [0.0; 3] {
            return (x, normal, v);
        }
    }
}

fn surface(normal: Vec3, roughness: f32, metalness: f32) -> Surface {
    Surface {
        normal,
        color: [0.8, 0.5, 0.2],
        roughness,
        metalness,
    }
}

/// The errors of a shape against the reference: for each roughness, the mean and the largest,
/// over `cases` places, a dielectric and a metal at each.
fn errors(beam: Beam, cases: usize, roughness: &[f32]) -> Vec<(f32, f64, f64)> {
    let l = Lamp::new(&light(beam));
    let mut random = Random(7);
    let places: Vec<_> = (0..cases).map(|_| case(&l, &mut random)).collect();
    roughness
        .iter()
        .map(|&r| {
            let mut errors = vec![];
            for &(x, normal, v) in &places {
                for metalness in [0.0, 1.0] {
                    let s = surface(normal, r, metalness);
                    let got = shade(&l, &s, v, x);
                    let want = reference(&l, &s, v, x);
                    let sum = |c: [f64; 3]| c.iter().sum::<f64>();
                    let got = sum(got.map(f64::from));
                    let want = sum(want);
                    errors.push((got - want).abs() / want.max(arriving(&l, x, normal)));
                }
            }
            #[allow(clippy::cast_precision_loss)]
            let mean = errors.iter().sum::<f64>() / errors.len() as f64;
            (r, mean, errors.iter().copied().fold(0.0, f64::max))
        })
        .collect()
}

/// How the shape of `light` spreads the power of a bulb toward `x`: `4 cos θ` in front of a flat
/// light, `4 sin θ / π` around a tube.
fn spread(light: &Light, x: Vec3) -> f32 {
    let from_light = (x - light.at).normalized().unwrap();
    match light.beam {
        Beam::Rectangle { toward, .. } | Beam::Disc { toward, .. } => {
            4.0 * from_light.dot(toward.normalized().unwrap()).max(0.0)
        }
        Beam::Tube { along, .. } => {
            let cos = from_light.dot(along.normalized().unwrap());
            4.0 * (1.0 - cos * cos).sqrt() / PI
        }
        _ => 1.0,
    }
}

/// What a bulb of the same strength at the middle of `light` gives `s` at `x` seen from `v`, as
/// `lamp` in shader.wgsl has it, times [`spread`].
fn bulb(light: &Light, s: &Surface, v: Vec3, x: Vec3) -> [f32; 3] {
    let l = Lamp::new(&Light {
        beam: Beam::Around,
        ..*light
    });
    let way = light.at - x;
    let d2 = way.length_squared();
    let r = brdf::reflected(s, v, way / d2.sqrt());
    std::array::from_fn(|i| l.color[i] * fade(&l, x) / d2 * r[i] * spread(light, x))
}

const ROUGHNESS: [f32; 4] = [0.1, 0.25, 0.5, 1.0];

fn report(line: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{line}");
}

/// The issue's number: each type against many samples over its area. The error is of the light
/// given back, over the light that arrives at the point (what a white matt surface would give
/// back) or the light given back, whichever is more: the dark side of a sharp shine counts, but
/// not as a share of nothing.
#[test]
fn each_area_light_matches_many_samples_over_it() {
    for (name, beam) in [
        ("rectangle", rectangle()),
        ("disc", disc()),
        ("tube", tube()),
    ] {
        for (roughness, mean, most) in errors(beam, 12, &ROUGHNESS) {
            report(&format!(
                "{name}, roughness {roughness}: mean {:.2}%, most {:.2}%",
                mean * 100.0,
                most * 100.0
            ));
            assert!(mean < 0.03, "{name}, {roughness}: {mean}");
            assert!(most < 0.1, "{name}, {roughness}: {most}");
            // A rough surface is near a cosine, which LTC has exactly.
            if roughness >= 1.0 {
                assert!(mean < 0.01 && most < 0.05, "{name}: {mean} {most}");
            }
        }
    }
}

/// Points over a sphere of `radius` around `middle`, each with its share of the sphere's area.
fn sphere_points(middle: Vec3, radius: f32, n: u32) -> impl Iterator<Item = (Vec3, f32)> {
    let golden = PI * (3.0 - 5f32.sqrt());
    #[allow(clippy::cast_precision_loss)] // Small numbers.
    (0..n).map(move |i| {
        let y = 1.0 - 2.0 * (i as f32 + 0.5) / n as f32;
        let r = (1.0 - y * y).sqrt();
        let a = golden * i as f32;
        let way = Vec3::new(r * a.cos(), y, r * a.sin());
        (middle + way * radius, 4.0 * PI * radius * radius / n as f32)
    })
}

/// The light that arrives at `x` facing `normal`, over π, as the shader has it.
fn arrives(l: &Lamp, x: Vec3, normal: Vec3) -> f32 {
    polygon(l, x).map_or(0.0, |(corners, edges)| {
        let middle = corners.iter().fold(Vec3::ZERO, |a, &c| a + c);
        let f = vector_form_factor(&corners, &edges);
        let f = if f.dot(middle) < 0.0 { -f } else { f };
        clipped(f, normal)
    })
}

/// "An area light shrunk to a point matches a point light of the same power", in two parts.
/// First the power: what goes through a sphere around the light is `4π` times the intensity of
/// the bulb of the same strength, for lights of any size.
#[test]
fn an_area_light_gives_out_as_much_light_as_a_bulb_of_the_same_strength() {
    let shrunk = [
        Beam::Rectangle {
            toward: Vec3::new(0.2, -1.0, 0.1),
            across: Vec3::X,
            size: [0.01, 0.02],
            visible: false,
        },
        Beam::Disc {
            toward: Vec3::new(0.2, -1.0, 0.1),
            radius: 0.01,
            visible: false,
        },
        Beam::Tube {
            along: Vec3::new(1.0, 0.1, 0.4),
            length: 0.02,
            radius: 0.005,
            visible: false,
        },
    ];
    for beam in [rectangle(), disc(), tube()].into_iter().chain(shrunk) {
        let light = light(beam);
        let l = Lamp::new(&light);
        let bulb = Lamp::new(&Light {
            beam: Beam::Around,
            ..light
        });
        let mut power = 0.0f64;
        for (x, area) in sphere_points(light.at, 4.0, 40_000) {
            let normal = (light.at - x).normalized().unwrap();
            // Its light over π, times π, is what arrives.
            power += f64::from(l.color[0] * PI * arrives(&l, x, normal) * area);
        }
        let expected = 4.0 * f64::from(PI * bulb.color[0]);
        let error = (power - expected).abs() / expected;
        report(&format!("{beam:?}: power off by {:.3}%", error * 100.0));
        assert!(error < 0.01, "{beam:?}: {power} against {expected}");
    }
}

/// Then each point: a light a centimetre across gives what the bulb gives, times how its shape
/// spreads the same power, `4 cos θ` in front of a flat one and `4 sin θ / π` around a tube. The
/// light that enters a surface matches closely. The shine matches as well as the fit of LTC to
/// GGX at that angle, which a light of any size shares.
#[test]
fn an_area_light_shrunk_to_a_point_lights_as_a_bulb() {
    let shrunk = [
        Beam::Rectangle {
            toward: Vec3::new(0.2, -1.0, 0.1),
            across: Vec3::X,
            size: [0.01, 0.01],
            visible: false,
        },
        Beam::Disc {
            toward: Vec3::new(0.2, -1.0, 0.1),
            radius: 0.005,
            visible: false,
        },
        Beam::Tube {
            along: Vec3::new(1.0, 0.1, 0.4),
            length: 0.01,
            radius: 0.005,
            visible: false,
        },
    ];
    for beam in shrunk {
        let light = light(beam);
        let l = Lamp::new(&light);
        let mut random = Random(9);
        let places: Vec<_> = (0..150).map(|_| case(&l, &mut random)).collect();
        // What arrives: the light of a cosine, exact for any small polygon.
        let intensity = Lamp::new(&Light {
            beam: Beam::Around,
            ..light
        })
        .color[0];
        let mut worst = 0.0f32;
        for &(x, normal, _) in &places {
            let got = l.color[0] * arrives(&l, x, normal);
            let way = light.at - x;
            let nl = normal.dot(way.normalized().unwrap()).max(0.0);
            let want = intensity / way.length_squared() * nl / PI * spread(&light, x);
            worst = worst.max((got - want).abs() / want);
        }
        report(&format!("{beam:?}: arrives within {:.4}%", worst * 100.0));
        assert!(worst < 2e-3, "{beam:?}: {worst}");
        // What a surface gives back.
        for roughness in ROUGHNESS {
            for metalness in [0.0, 1.0] {
                let (mut sum, mut most) = (0.0, 0.0f32);
                for &(x, normal, v) in &places {
                    let s = surface(normal, roughness, metalness);
                    let got: f32 = shade(&l, &s, v, x).iter().sum();
                    let want: f32 = bulb(&light, &s, v, x).iter().sum();
                    let flat: f32 = bulb(&light, &surface(normal, 1.0, 0.0), v, x).iter().sum();
                    let error = (got - want).abs() / want.max(flat);
                    sum += error;
                    most = most.max(error);
                }
                #[allow(clippy::cast_precision_loss)]
                let mean = sum / places.len() as f32;
                report(&format!(
                    "{:?}, roughness {roughness}, metal {metalness}: mean {:.2}%, most {:.2}%",
                    l.shape,
                    mean * 100.0,
                    most * 100.0
                ));
                if metalness == 0.0 {
                    assert!(mean < 0.01, "{beam:?} {roughness}: {mean}");
                }
                assert!(
                    mean < 0.08 && most < 0.35,
                    "{beam:?} {roughness}: {mean} {most}"
                );
            }
        }
    }
}

/// The light of a cap of a sphere cut at the horizon, against many samples over it.
#[test]
fn a_sphere_cut_at_the_horizon_gives_what_its_samples_give() {
    for sin2 in [0.001f32, 0.05, 0.3, 0.8] {
        let sigma = sin2.sqrt().asin();
        for cos in [1.0f32, 0.7, 0.3, 0.1, 0.0, -0.1, -0.3, -0.7] {
            let axis = Vec3::new((1.0 - cos * cos).sqrt(), 0.0, cos);
            let (e1, e2, _) = crate::view::axes(axis);
            // Over the cap, by its solid angle.
            let n = 400u32;
            let mut sum = 0.0f64;
            for i in 0..n {
                for j in 0..n {
                    let u = (f64::from(i) + 0.5) / f64::from(n);
                    let phi = (f64::from(j) + 0.5) / f64::from(n) * std::f64::consts::TAU;
                    let c = 1.0 - u * (1.0 - f64::from(sigma).cos());
                    let s = (1.0 - c * c).sqrt();
                    #[allow(clippy::cast_possible_truncation)]
                    let way =
                        axis * c as f32 + e1 * (s * phi.cos()) as f32 + e2 * (s * phi.sin()) as f32;
                    sum += f64::from(way.z.max(0.0));
                }
            }
            let solid = std::f64::consts::TAU * (1.0 - f64::from(sigma).cos());
            let want = sum / f64::from(n * n) * solid / std::f64::consts::PI;
            let got = f64::from(sphere(cos, sin2));
            assert!(
                (got - want).abs() < 2e-3 * f64::from(sin2) + 1e-7,
                "sin² {sin2}, cos {cos}: {got} against {want}"
            );
        }
    }
}

/// Fits a few cells again: the table holds them, as near the lobe as a fit from its
/// neighbour's gets.
#[test]
fn the_table_is_the_fit() {
    for (r, c) in [(31, 0), (20, 7), (12, 20), (6, 28), (2, 31)] {
        let (roughness, nv) = place(r, c, LTC_SIDE);
        let lobe = Lobe::new(roughness, nv);
        let start = [1.0, 1.0, 0.0];
        let fresh = lobe.fit(start);
        let ours = LTC[r][c];
        let again = stored(&lobe, fresh);
        // The same matrix, or one as good.
        let error_of = |cell: [f32; 4]| {
            let [m00, m02, m20, m22] = cell.map(f64::from);
            let inverse = [[m00, 0.0, m02], [0.0, 1.0, 0.0], [m20, 0.0, m22]];
            lobe.error(&super::fit::inverse(&inverse))
        };
        let (table_error, fresh_error) = (error_of(ours), error_of(again));
        assert!(
            table_error <= fresh_error * 1.05 + 1e-12,
            "{r}, {c}: {ours:?} {table_error} against {again:?} {fresh_error}"
        );
    }
    // Rough and straight on, the lobe is near a cosine.
    let [m00, m02, m20, m22] = LTC[LTC_SIDE - 1][0];
    assert!(
        (m00 - 1.0).abs() < 0.05 && m02.abs() < 1e-3 && m20.abs() < 1e-3,
        "{m00} {m02} {m20}"
    );
    assert!((m22 - 1.0).abs() < 0.15, "{m22}");
}

#[test]
fn a_lamp_has_the_shape_and_radiance_of_its_light() {
    let pi = PI;
    let r = Lamp::new(&light(rectangle()));
    assert_eq!(r.shape, RECTANGLE);
    let toward = v3(r.toward);
    assert!((toward.length() - 1.0).abs() < 1e-6);
    // Half its size, across the way it faces and across each other.
    assert!((v3(r.across).length() - 0.6).abs() < 1e-6);
    assert!((v3(r.up).length() - 0.25).abs() < 1e-6);
    assert!(v3(r.across).dot(toward).abs() < 1e-6 && v3(r.up).dot(toward).abs() < 1e-6);
    assert!(v3(r.across).dot(v3(r.up)).abs() < 1e-6);
    // A radiance of 4 I / A: power π L A = 4π I.
    assert!((r.color[0] - 4.0 * pi / 0.6).abs() < 1e-4, "{}", r.color[0]);
    let d = Lamp::new(&light(disc()));
    assert_eq!((d.shape, d.radius), (DISC, 0.4));
    assert!((d.color[0] - 4.0 * pi / (pi * 0.16)).abs() < 1e-3);
    let t = Lamp::new(&light(tube()));
    assert_eq!((t.shape, t.radius), (TUBE, 0.05));
    assert!((v3(t.across).length() - 0.75).abs() < 1e-6);
    assert!((t.color[0] - 2.0 * pi / (pi * 0.05 * 1.5)).abs() < 1e-3);
    // An area light needs no cone, and culling sees a sphere around it.
    assert_eq!((t.cos_outer, t.scale, t.offset), (-1.0, 0.0, 1.0));
    // No size, no way and an across along the way: still a finite light, of the least size.
    let odd = Lamp::new(&light(Beam::Rectangle {
        toward: Vec3::ZERO,
        across: Vec3::Y,
        size: [0.0, -1.0],
        visible: false,
    }));
    assert_eq!(odd.toward, [0.0, -1.0, 0.0]);
    assert!(v3(odd.across).length() > 0.0 && odd.color[0].is_finite());
    assert!((v3(odd.across).length() - SMALLEST_AREA / 2.0).abs() < 1e-9);
    // Along the way on a diagonal, where rounding leaves a tiny part across it: still a
    // rectangle of its size, across the way.
    for way in [Vec3::new(1.0, 1.0, 0.0), Vec3::new(0.3, -0.7, 0.2)] {
        let diagonal = Lamp::new(&light(Beam::Rectangle {
            toward: way,
            across: way * 3.0,
            size: [1.2, 0.5],
            visible: false,
        }));
        let (across, up, toward) = (v3(diagonal.across), v3(diagonal.up), v3(diagonal.toward));
        assert!((across.length() - 0.6).abs() < 1e-6, "{across:?}");
        assert!((up.length() - 0.25).abs() < 1e-6, "{up:?}");
        assert!(across.dot(toward).abs() < 1e-6 && up.dot(toward).abs() < 1e-6);
    }
    let odd = Lamp::new(&light(Beam::Tube {
        along: Vec3::ZERO,
        length: f32::NAN,
        radius: 0.0,
        visible: false,
    }));
    assert!(odd.color[0].is_finite() && odd.radius == SMALLEST_AREA);
    assert!(
        Beam::Disc {
            toward: Vec3::Y,
            radius: 1.0,
            visible: false,
        }
        .is_area()
    );
    assert!(!Beam::Around.is_area());
}

#[test]
fn a_flat_light_gives_nothing_behind_it_and_a_tube_nothing_on_its_axis() {
    let l = Lamp::new(&light(rectangle()));
    let s = surface(Vec3::Y, 0.5, 0.0);
    let behind = v3(l.at) - v3(l.toward);
    assert_eq!(shade(&l, &s, Vec3::Y, behind), [0.0; 3]);
    let t = Lamp::new(&light(tube()));
    // There it shows only its end, which gives no light: the rectangle that faces the point
    // lies edge on.
    let on_axis = v3(t.at) + v3(t.across) * 3.0;
    let side = v3(t.at) + v3(t.across).cross(Vec3::Y).normalized().unwrap() * 2.0;
    let end: f32 = shade(
        &t,
        &surface(-v3(t.toward), 0.5, 0.0),
        -v3(t.toward),
        on_axis,
    )
    .iter()
    .sum();
    let toward_middle = (v3(t.at) - side).normalized().unwrap();
    let beside: f32 = shade(&t, &surface(toward_middle, 0.5, 0.0), toward_middle, side)
        .iter()
        .sum();
    assert!(end < beside * 1e-4, "{end} {beside}");
    // Beyond its reach.
    let far = Lamp { reach: 1.0, ..l };
    assert_eq!(
        shade(&far, &s, Vec3::Y, v3(l.at) + v3(l.toward) * 2.0),
        [0.0; 3]
    );
    assert!((OCTAGON * OCTAGON * 2.0 * 2f32.sqrt() - PI).abs() < 1e-6);
}

/// One case for the shader: a lamp, a surface, the way to the eye and the point.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Case {
    normal: [f32; 3],
    roughness: f32,
    color: [f32; 3],
    metalness: f32,
    to_eye: [f32; 3],
    lamp: u32,
    world: [f32; 3],
    pad: u32,
}

const CASES: &str = "
struct Case {
    normal: vec3f,
    roughness: f32,
    color: vec3f,
    metalness: f32,
    to_eye: vec3f,
    lamp: u32,
    world: vec3f,
    pad: u32,
}
@group(0) @binding(0) var<storage, read> cases: array<Case>;
@group(0) @binding(1) var<storage, read> lamps: array<Lamp>;
@group(0) @binding(2) var<storage, read_write> results: array<vec4f>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let i = id.x;
    if i >= arrayLength(&cases) {
        return;
    }
    let c = cases[i];
    let s = Surface(c.normal, c.color, c.roughness, c.metalness);
    results[i] = vec4f(area_light(lamps[c.lamp], s, seen(s, c.to_eye), c.world), 0.0);
}
";

/// The shader gives the light that [`shade`] gives, for each shape, roughness and metal. A
/// machine without a graphics card checks only the calls.
#[test]
fn the_shader_gives_the_same_light() {
    use wgpu::util::DeviceExt;
    let (gpu, draws) = match pollster::block_on(crate::Gpu::new()) {
        Ok(gpu) => (gpu, true),
        Err(e) => {
            report(&format!("SKIPPED the light of the shader: {e}"));
            (crate::Gpu::noop(), false)
        }
    };
    let lamps: Vec<Lamp> = [rectangle(), disc(), tube()]
        .into_iter()
        .chain([Beam::Rectangle {
            toward: -Vec3::Y,
            across: Vec3::X,
            size: [0.01, 0.01],
            visible: false,
        }])
        .map(|b| Lamp::new(&light(b)))
        .collect();
    let mut random = Random(5);
    let (mut cases, mut expected, mut scales) = (vec![], vec![], vec![]);
    for (k, l) in (0u32..).zip(&lamps) {
        for _ in 0..30 {
            let (x, normal, v) = case(l, &mut random);
            for roughness in [0.0, 0.1, 0.5, 1.0] {
                for metalness in [0.0, 1.0] {
                    let s = surface(normal, roughness, metalness);
                    let light = shade(l, &s, v, x);
                    expected.push(light);
                    // Against what arrives, as the other tests measure.
                    scales.push((l.color[0] * arrives(l, x, normal)).max(light.iter().sum()));
                    cases.push(Case {
                        normal: [normal.x, normal.y, normal.z],
                        roughness,
                        color: s.color,
                        metalness,
                        to_eye: [v.x, v.y, v.z],
                        lamp: k,
                        world: [x.x, x.y, x.z],
                        pad: 0,
                    });
                }
            }
        }
    }
    let source = crate::brdf::wgsl(0, 3)
        + include_str!("../brdf.wgsl")
        + &crate::cluster::wgsl()
        + &wgsl()
        + CASES;
    let device = &gpu.device;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("area cases"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("area cases"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let storage = |label, contents: &[u8]| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents,
            usage: wgpu::BufferUsages::STORAGE,
        })
    };
    let input = storage("cases", bytemuck::cast_slice(&cases));
    let lamp_buffer = storage("lamps", bytemuck::cast_slice(&lamps));
    let size = (expected.len() * 16) as u64;
    let output = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("results"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let tables = crate::brdf::tables(device);
    let entries: Vec<wgpu::BindGroupEntry> = [&input, &lamp_buffer, &output, &tables]
        .iter()
        .zip(0..)
        .map(|(b, binding)| wgpu::BindGroupEntry {
            binding,
            resource: b.as_entire_binding(),
        })
        .collect();
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        let count = u32::try_from(cases.len()).unwrap();
        pass.dispatch_workgroups(count.div_ceil(64), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &read, 0, size);
    gpu.queue.submit([encoder.finish()]);
    read.map_async(wgpu::MapMode::Read, .., |_| ());
    gpu.wait().unwrap();
    let bytes = read.get_mapped_range(..).unwrap();
    let got: &[[f32; 4]] = bytemuck::cast_slice(&bytes);
    if !draws {
        return;
    }
    let mut worst = 0.0f32;
    for (i, ((got, expected), scale)) in got.iter().zip(&expected).zip(scales).enumerate() {
        for c in 0..3 {
            let error = (got[c] - expected[c]).abs() / scale;
            worst = worst.max(error);
            // The sharpest shine of a centimetre's light reaches 0.5%.
            assert!(error < 1e-2, "case {i}, {c}: {got:?} {expected:?}");
        }
    }
    report(&format!(
        "the shader is within {:.4}% of the Rust",
        worst * 100.0
    ));
}

/// The fit of `θ / sin θ` is within 0.1% of it, from the smallest angles to near π.
#[test]
fn the_fit_of_the_angle_over_its_sine_holds() {
    for i in 0..=1000u16 {
        let theta = f64::from(i) / 1000.0 * 3.1;
        let exact = if theta == 0.0 {
            1.0
        } else {
            theta / theta.sin()
        } / std::f64::consts::TAU;
        #[allow(clippy::cast_possible_truncation)]
        let fit = f64::from(angle_over_sine(theta.cos() as f32));
        assert!(
            (fit - exact).abs() / exact < 1e-3,
            "{theta}: {fit} against {exact}"
        );
    }
}

/// `beam` with its shape shown.
fn shown(beam: Beam) -> Beam {
    match beam {
        Beam::Rectangle {
            toward,
            across,
            size,
            ..
        } => Beam::Rectangle {
            toward,
            across,
            size,
            visible: true,
        },
        Beam::Disc { toward, radius, .. } => Beam::Disc {
            toward,
            radius,
            visible: true,
        },
        Beam::Tube {
            along,
            length,
            radius,
            ..
        } => Beam::Tube {
            along,
            length,
            radius,
            visible: true,
        },
        other => other,
    }
}

/// Each triangle of `f`: its area times its normal.
fn triangles(f: &crate::Figure) -> Vec<(Vec3, Vec3)> {
    f.indices
        .chunks(3)
        .map(|t| {
            let [a, b, c] = [0, 1, 2].map(|i| f.positions[t[i] as usize]);
            ((a + b + c) * (1.0 / 3.0), (b - a).cross(c - a) * 0.5)
        })
        .collect()
}

/// Off, and for a light that isn't an area, nothing is drawn: the picture is as before.
#[test]
fn a_light_shows_only_when_asked() {
    for beam in [rectangle(), disc(), tube()] {
        assert!(!beam.shows());
        assert!(surfaces(&light(beam)).is_none());
        assert!(shown(beam).shows());
        assert!(surfaces(&light(shown(beam))).is_some());
    }
    let cone = Beam::Cone {
        toward: -Vec3::Y,
        inner: 0.1,
        outer: 0.2,
    };
    for beam in [Beam::Around, Beam::Parallel { toward: -Vec3::Y }, cone] {
        assert_eq!(shown(beam), beam);
        assert!(!beam.shows());
        assert!(surfaces(&light(beam)).is_none());
    }
}

/// The glowing side has the shape and size of the light and faces where it shines: the front of a
/// rectangle or a disc, the round side of a tube, outward. The dark side is the rest, facing away.
#[test]
fn a_light_that_shows_has_its_own_shape() {
    for (beam, area) in [
        (rectangle(), 1.2 * 0.5),
        (disc(), PI * 0.4 * 0.4),
        (tube(), 2.0 * PI * 0.05 * 1.5),
    ] {
        let l = light(shown(beam));
        let lamp = Lamp::new(&l);
        let [glowing, dark] = surfaces(&l).unwrap();
        assert_eq!(glowing.emissive, lamp.color);
        assert_eq!(glowing.color, [0; 3]);
        assert!(glowing.normals.iter().all(|&n| n == Vec3::ZERO), "unlit");
        assert_eq!(dark.emissive, [0.0; 3]);
        assert_eq!(dark.color, DARK);
        for f in [&glowing, &dark] {
            assert_eq!(f.positions.len(), f.normals.len());
            assert!(f.indices.iter().all(|&i| (i as usize) < f.positions.len()));
            assert_eq!(f.indices.len() % 3, 0);
            assert!(!f.double_sided);
        }
        let (at, toward, along) = (v3(lamp.at), v3(lamp.toward), v3(lamp.across));
        let front = triangles(&glowing);
        let sum: f32 = front.iter().map(|(_, n)| n.length()).sum();
        // A polygon of 32 sides has 0.6 % less area than its circle.
        assert!((sum / area - 1.0).abs() < 0.01, "{sum} {area}");
        let back = triangles(&dark);
        if matches!(beam, Beam::Tube { .. }) {
            let along = along.normalized().unwrap();
            for (middle, n) in front {
                let out = middle - at;
                let out = out - along * out.dot(along);
                assert!(n.dot(out) > 0.0 && n.dot(along).abs() < 1e-4);
            }
            // The ends, as wide as the tube.
            let ends: f32 = back.iter().map(|(_, n)| n.length()).sum();
            assert!(
                (ends / (2.0 * PI * 0.05 * 0.05) - 1.0).abs() < 0.01,
                "{ends}"
            );
            for (middle, n) in &back {
                assert!(n.dot(along) * (*middle - at).dot(along) > 0.0, "away");
            }
            for (&p, &n) in dark.positions.iter().zip(dark.normals.iter()) {
                assert!(n.dot(p - at) > 0.0, "away");
            }
            for &p in glowing.positions.iter() {
                let d = p - at;
                let off = d - along * d.dot(along);
                assert!((off.length() - lamp.radius).abs() < 1e-4);
                assert!(d.dot(along).abs() <= v3(lamp.across).length() + 1e-4);
            }
        } else {
            assert!(front.iter().all(|(_, n)| n.dot(toward) > 0.0));
            assert!(back.iter().all(|(_, n)| n.dot(toward) < 0.0));
            let backs: f32 = back.iter().map(|(_, n)| n.length()).sum();
            assert!((backs - sum).abs() < 1e-4);
            assert!(dark.normals.iter().all(|&n| n == -toward));
            // Behind the light, so that it doesn't light its own back.
            for &p in dark.positions.iter() {
                assert!((p - at).dot(toward) < -SMALLEST_AREA * 0.9);
                assert_eq!(
                    shade(&lamp, &surface(-toward, 0.5, 0.0), -toward, p),
                    [0.0; 3]
                );
            }
            assert!(
                glowing
                    .positions
                    .iter()
                    .all(|&p| (p - at).dot(toward).abs() < 1e-5)
            );
        }
    }
}

/// What the surface of a light gives out is what its shine on a mirror shows, where the mirror
/// sees the middle of the light: the light looks the same seen straight or in a mirror.
#[test]
fn a_light_that_shows_glows_as_much_as_its_shine_on_a_mirror() {
    for beam in [rectangle(), disc(), tube()] {
        let l = light(shown(beam));
        let lamp = Lamp::new(&l);
        let at = v3(lamp.at);
        // A point in front of the light, where it shines most.
        let out = match beam {
            Beam::Tube { .. } => crate::view::axes(v3(lamp.toward)).0,
            _ => v3(lamp.toward),
        };
        let world = at + out * 0.6;
        let mirror = Surface {
            color: [1.0; 3],
            ..surface(-out, SMOOTHEST, 1.0)
        };
        // Straight along the normal, then a little aside.
        let aside = crate::view::axes(out).0;
        for (world, to_eye) in [
            (world, -out),
            (
                world + aside * 0.05,
                (aside * 0.1 - out).normalized().unwrap(),
            ),
        ] {
            let seen = shade(&lamp, &mirror, to_eye, world);
            let fade = fade(&lamp, world);
            let [glowing, _] = surfaces(&l).unwrap();
            for i in 0..3 {
                let (shine, own) = (seen[i] / fade, glowing.emissive[i]);
                assert!(own > 0.0);
                assert!(
                    (shine / own - 1.0).abs() < 0.01,
                    "{beam:?} {i}: {shine} {own}"
                );
            }
        }
    }
}
