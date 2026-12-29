use super::*;
use crate::light::lamps;
use crate::{Beam, Canvas, Material, Renderer, Shape, Thing};
use kepler_math::{Quat, Transform};

const VIEW: View = View {
    eye: Vec3::new(2.0, 6.0, 9.0),
    target: Vec3::new(0.0, 0.0, -4.0),
    angle: 1.0,
    to_sun: Vec3::Y,
    shadows: 20.0,
    sight: 200.0,
};

const ASPECT: f32 = 16.0 / 9.0;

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
}

/// Bulbs and spots of every size around what the view sees, some cones wider than a half space.
fn scattered(count: usize, random: &mut Random) -> Vec<Light> {
    (0..count)
        .map(|i| {
            let at = Vec3::new(
                random.between(-15.0, 15.0),
                random.between(-1.0, 6.0),
                random.between(-40.0, 8.0),
            );
            let beam = match i % 3 {
                0 => Beam::Around,
                _ => {
                    let outer = if i % 9 == 1 {
                        random.between(1.6, 3.0)
                    } else {
                        random.between(0.05, 1.2)
                    };
                    Beam::Cone {
                        toward: Vec3::new(
                            random.between(-1.0, 1.0),
                            random.between(-1.0, 0.3),
                            random.between(-1.0, 1.0),
                        ),
                        inner: outer * 0.5,
                        outer,
                    }
                }
            };
            Light {
                at,
                color: [255, 200, 150],
                strength: 1.0,
                reach: random.between(0.3, 4.0),
                beam,
                shadows: false,
                cookie: None,
            }
        })
        .collect()
}

/// A point that the view sees, at a depth between the near plane and 120 m, more of them near.
fn seen(random: &mut Random) -> Vec3 {
    let (x, y) = (random.between(-1.0, 1.0), random.between(-1.0, 1.0));
    let way = VIEW.ray(ASPECT, x, y);
    let ahead = (VIEW.target - VIEW.eye).normalized().unwrap();
    let depth = NEAR * (120.0 / NEAR).powf(random.next());
    VIEW.eye + way * (depth / way.dot(ahead))
}

/// Whether a lamp gives a point any light, as `lamp` in the shader has it.
fn reaches(l: &Lamp, p: Vec3) -> bool {
    let way = Vec3::new(l.at[0], l.at[1], l.at[2]) - p;
    let d2 = way.length_squared();
    if d2 < 1e-12 || d2 >= l.reach * l.reach {
        return false;
    }
    let to_light = way * (1.0 / d2.sqrt());
    l.cone(-to_light) > 0.0
}

#[test]
fn a_point_lies_in_the_box_of_its_cluster() {
    let grid = Grid::new(&VIEW, ASPECT, 0, 0, true);
    let mut random = Random(1);
    let mut slices = std::collections::BTreeSet::new();
    for _ in 0..20_000 {
        let p = seen(&mut random);
        let c = grid.cluster_of(p);
        assert!(c < CLUSTERS);
        slices.insert(c / (TILES[0] * TILES[1]));
        let (low, high) = grid.bounds(c);
        let e = grid.eye(p, 1.0);
        let inside = |a: f32, l: f32, h: f32| l <= a && a <= h;
        assert!(
            inside(e.x, low.x, high.x) && inside(e.y, low.y, high.y) && inside(e.z, low.z, high.z),
            "{p:?} is {e:?}, outside {low:?} {high:?} of {c}"
        );
    }
    // From the near plane to 120 m covers most slices.
    assert!(slices.len() >= 18, "{slices:?}");
    // The last slice ends at the far plane, and the boxes of one tile grow with depth.
    let last = grid.bounds(CLUSTERS - 1);
    assert!((-last.0.z - FAR * (1.0 + MARGIN)).abs() < 1.0, "{last:?}");
    let first = grid.bounds(0);
    assert!((-first.1.z - NEAR).abs() < 1e-3, "{first:?}");
}

/// The number the issue asks for: culling never leaves out a lamp that reaches a point, against
/// every lamp without culling.
#[test]
fn culling_never_leaves_out_a_lamp_that_reaches_a_point() {
    let mut random = Random(7);
    let lights = scattered(300, &mut random);
    let clusters = Clusters::new(&VIEW, ASPECT, &lights);
    assert!(
        clusters.most() <= CLUSTER_LIGHTS as usize,
        "{}",
        clusters.most()
    );
    let (all, _) = lamps(&lights, VIEW.eye);
    let (given, _) = chosen(&lights, VIEW.eye);
    let (mut lit, mut read, mut points) = (0, 0, 0);
    for _ in 0..50_000 {
        let p = seen(&mut random);
        let listed = clusters.at(p);
        for (lamp, &index) in all.iter().zip(&given) {
            if reaches(lamp, p) {
                lit += 1;
                assert!(listed.contains(&index), "{p:?} misses light {index}");
            }
        }
        read += listed.len();
        points += 1;
    }
    // Many points are lit, and a pixel reads a few lamps of 300.
    assert!(lit > 10_000, "{lit}");
    #[allow(clippy::cast_precision_loss)] // Small numbers.
    let mean = read as f64 / f64::from(points);
    assert!(mean < 15.0, "a pixel reads {mean} lamps");
    assert!(clusters.mean() < 30.0, "{}", clusters.mean());
}

/// A small picture, so that half a pixel is much more than the margin.
const SMALL: [u32; 2] = [64, 36];

/// A point that a pixel at a side of a jittered picture of [`SMALL`] may show, up to half a
/// pixel outside the picture, and the way out of it. It lies just before the far end of a slice,
/// where the box of an outer cluster is no wider than the picture.
fn at_a_side(random: &mut Random) -> (Vec3, Vec3) {
    #[allow(clippy::cast_precision_loss)] // Small numbers.
    let half_pixel = SMALL.map(|n| 1.0 / n as f32);
    let (x, y) = (
        random.between(-1.0 - half_pixel[0], 1.0 + half_pixel[0]),
        random.between(-1.0 - half_pixel[1], 1.0 + half_pixel[1]),
    );
    let ((right, up, _), _) = VIEW.frame(ASPECT);
    let (side, beyond) = (random.next(), random.next());
    let past = |n: f32| 1.0 + beyond * n;
    let (x, y, out) = match side {
        side if side < 0.25 => (past(half_pixel[0]), y, right),
        side if side < 0.5 => (-past(half_pixel[0]), y, -right),
        side if side < 0.75 => (x, past(half_pixel[1]), up),
        _ => (x, -past(half_pixel[1]), -up),
    };
    let way = VIEW.ray(ASPECT, x, y);
    let ahead = (VIEW.target - VIEW.eye).normalized().unwrap();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // From 0 to 20.
    let slice = (random.next() * 20.0) as u32;
    #[allow(clippy::cast_precision_loss)] // Small numbers.
    let depth = NEAR * ((slice + 1) as f32 / slice_scale()).exp() * 0.999;
    (VIEW.eye + way * (depth / way.dot(ahead)), out * depth)
}

/// With jitter, a pixel at a side reads the lamps of a point outside the picture. Each point has
/// a small bulb just beyond it, which a cluster that ends at the picture's side, grown only by
/// the margin, leaves out.
#[test]
fn culling_leaves_out_no_lamp_at_the_sides_of_a_jittered_picture() {
    let mut random = Random(5);
    let (points, lights): (Vec<Vec3>, Vec<Light>) = (0..200)
        .map(|_| {
            let (p, out) = at_a_side(&mut random);
            // As far out as it reaches, both in proportion to the depth.
            let reach = out.length() * 0.01;
            let bulb = Light {
                at: p + out * 0.005,
                color: [255; 3],
                strength: 1.0,
                reach,
                beam: Beam::Around,
                shadows: false,
                cookie: None,
            };
            (p, bulb)
        })
        .unzip();
    let (all, _) = lamps(&lights, VIEW.eye);
    let (given, _) = chosen(&lights, VIEW.eye);
    let misses = |clusters: &Clusters| {
        let mut misses = 0;
        for &p in &points {
            let listed = clusters.at(p);
            for (lamp, &index) in all.iter().zip(&given) {
                misses += usize::from(reaches(lamp, p) && !listed.contains(&index));
            }
        }
        misses
    };
    let jittered = Clusters::jittered(&VIEW, SMALL, &lights);
    assert!(jittered.most() <= CLUSTER_LIGHTS as usize);
    assert_eq!(misses(&jittered), 0, "lamps that culling leaves out");
    // Without jitter the grid is as before, and these points are outside the picture.
    let plain = Clusters::new(&VIEW, ASPECT, &lights);
    let missed = misses(&plain);
    assert!(missed > 50, "{missed}");
    // Only the outer clusters grow.
    let inner = TILES[0] + 1;
    assert_eq!(jittered.lists[inner as usize], plain.lists[inner as usize]);
    let (low, high) = Grid::new(&VIEW, ASPECT, 0, 0, true)
        .jittered(SMALL)
        .bounds(inner);
    assert_eq!(
        (low, high),
        Grid::new(&VIEW, ASPECT, 0, 0, true).bounds(inner)
    );
}

#[test]
fn a_spot_lists_fewer_clusters_than_a_bulb_of_the_same_reach() {
    let bulb = Light {
        at: Vec3::new(0.0, 3.0, -4.0),
        color: [255; 3],
        strength: 1.0,
        reach: 8.0,
        beam: Beam::Around,
        shadows: false,
        cookie: None,
    };
    let spot = Light {
        beam: Beam::Cone {
            toward: -Vec3::Y,
            inner: 0.1,
            outer: 0.3,
        },
        ..bulb
    };
    let wide = Light {
        beam: Beam::Cone {
            toward: -Vec3::Y,
            inner: 1.0,
            outer: 2.0,
        },
        ..bulb
    };
    let listing = |l: Light| {
        let clusters = Clusters::new(&VIEW, ASPECT, &[l]);
        clusters.lists.iter().filter(|l| !l.is_empty()).count()
    };
    let (bulb, spot, wide) = (listing(bulb), listing(spot), listing(wide));
    assert!(bulb > 100, "{bulb}");
    assert!(spot * 4 < bulb, "{spot} of {bulb}");
    // A cone wider than a half space is culled as a bulb.
    assert_eq!(wide, bulb);
}

#[test]
fn a_full_cluster_keeps_the_nearest_lamps_and_says_how_many_reach_it() {
    #[allow(clippy::cast_precision_loss)] // Small numbers.
    let lights: Vec<Light> = (0..200)
        .map(|i| Light {
            at: VIEW.target + Vec3::Y * (i as f32 * 0.01),
            color: [255; 3],
            strength: 1.0,
            reach: 3.0,
            beam: Beam::Around,
            shadows: false,
            cookie: None,
        })
        .collect();
    let clusters = Clusters::new(&VIEW, ASPECT, &lights);
    assert_eq!(clusters.most(), 200);
    let listed = clusters.at(VIEW.target);
    assert_eq!(listed.len(), CLUSTER_LIGHTS as usize);
    // The eye is above, so the highest are nearest.
    assert!(
        listed.iter().all(|&i| i >= 200 - CLUSTER_LIGHTS as usize),
        "{listed:?}"
    );
    // Parallel lights come first, for every pixel, and fill no cluster.
    let mut more = lights.clone();
    more.push(Light {
        beam: Beam::Parallel { toward: -Vec3::Y },
        ..lights[0]
    });
    let clusters = Clusters::new(&VIEW, ASPECT, &more);
    assert_eq!(clusters.at(VIEW.target)[0], 200);
    assert_eq!(clusters.at(VIEW.eye + Vec3::Y * 1000.0), [200]);
    assert_eq!(Clusters::new(&VIEW, ASPECT, &[]).mean(), 0.0);
}

fn gpu() -> (Gpu, bool) {
    match pollster::block_on(Gpu::new()) {
        Ok(gpu) => (gpu, true),
        Err(e) => {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "SKIPPED the clusters of the graphics card: {e}"
            );
            (Gpu::noop(), false)
        }
    }
}

/// The compute pass lists the same lamps as the Rust. A machine without a graphics card checks
/// only the calls.
#[test]
fn the_graphics_card_lists_what_the_rust_lists() {
    let (gpu, draws) = gpu();
    let mut random = Random(11);
    let lights = scattered(300, &mut random);
    // Jittered, so that the outer clusters grow too.
    let clusters = Clusters::jittered(&VIEW, SMALL, &lights);
    let binner = Binner::new(&gpu);
    let (lamps, first) = lamps(&lights, VIEW.eye);
    binner.write(&gpu, &lamps);
    let grid = Grid::new(&VIEW, ASPECT, first, lamps.len(), true).jittered(SMALL);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    binner.bin(&gpu, &mut encoder, &grid, None);
    let size = binner.clusters.size();
    let read = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_buffer_to_buffer(&binner.clusters, 0, &read, 0, size);
    gpu.queue.submit([encoder.finish()]);
    read.map_async(wgpu::MapMode::Read, .., |_| ());
    gpu.wait().unwrap();
    let bytes = read.get_mapped_range(..).unwrap();
    let words: &[u32] = bytemuck::cast_slice(&bytes);
    if !draws {
        return;
    }
    let mut differ = 0;
    for c in 0..CLUSTERS as usize {
        let start = CLUSTERS as usize + c * CLUSTER_LIGHTS as usize;
        let got = &words[start..start + words[c] as usize];
        if got != clusters.lists[c] {
            differ += 1;
        }
    }
    assert_eq!(differ, 0, "clusters of {CLUSTERS} list other lamps");
}

/// A floor and boxes under many lamps.
fn room() -> (Vec<Thing>, Vec<Light>) {
    let mut things = vec![Thing {
        shape: Shape::Box {
            half: Vec3::new(20.0, 0.1, 25.0),
        },
        at: Transform {
            position: Vec3::new(0.0, -0.1, -10.0),
            rotation: Quat::IDENTITY,
        },
        color: [180; 3],
        squares: true,
        glow: 0.0,
        material: Material::PLAIN,
    }];
    let mut random = Random(3);
    for _ in 0..30 {
        things.push(Thing {
            shape: Shape::Box {
                half: Vec3::new(0.5, random.between(0.3, 2.0), 0.5),
            },
            at: Transform {
                position: Vec3::new(random.between(-10.0, 10.0), 0.0, random.between(-30.0, 5.0)),
                rotation: Quat::from_axis_angle(Vec3::Y, random.next()),
            },
            color: [200, 190, 170],
            squares: false,
            glow: 0.0,
            material: Material::dielectric(random.next()),
        });
    }
    // Low over the floor, where the view sees them, so that each lights a small part of it.
    let mut lights = scattered(256, &mut random);
    for l in &mut lights {
        l.at = Vec3::new(
            random.between(-8.0, 8.0),
            random.between(0.1, 1.2),
            random.between(-25.0, 4.0),
        );
        l.reach = random.between(0.8, 2.5);
    }
    (things, lights)
}

fn picture(gpu: &Gpu, culled: bool, lights: &[Light], things: &[Thing]) -> Vec<u8> {
    let canvas = Canvas::new(gpu, [320, 180]);
    let mut renderer = Renderer::new(gpu, Canvas::FORMAT);
    renderer.culled = culled;
    renderer.set_lights(lights);
    renderer.draw(gpu, &canvas.frame(), &VIEW, things);
    canvas.read(gpu).unwrap()
}

/// The number the issue asks for, on the graphics card: with 256 lamps, culled pictures are those
/// that read every lamp, to the bit. A machine without a graphics card checks only the calls.
#[test]
fn culling_changes_no_pixel() {
    let (gpu, draws) = gpu();
    let (things, lights) = room();
    let culled = picture(&gpu, true, &lights, &things);
    let every = picture(&gpu, false, &lights, &things);
    let dark = picture(&gpu, true, &[], &things);
    if !draws {
        return;
    }
    let differ = |a: &[u8], b: &[u8]| a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| a != b).count();
    assert_eq!(differ(&culled, &every), 0, "pixels that culling changes");
    // The lamps light most of the floor.
    let lit = differ(&culled, &dark);
    assert!(lit > 320 * 180 / 3, "{lit} pixels lit");
}
