//! The light around in real pictures: a furnace, and a room in a mirror. A machine without a
//! graphics card skips these, and says so.

use kepler_math::{Transform, Vec3};
use kepler_render::ibl::Cube;
use kepler_render::{Canvas, Gpu, Material, Probe, Renderer, Shape, Thing, View};
use std::io::Write;

const SIZE: u32 = 200;

fn gpu() -> Option<Gpu> {
    match pollster::block_on(Gpu::new()) {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "SKIPPED a test that draws: {e}");
            None
        }
    }
}

fn thing(shape: Shape, position: Vec3, color: [u8; 3], material: Material) -> Thing {
    Thing {
        shape,
        at: Transform {
            position,
            ..Transform::default()
        },
        color,
        squares: false,
        glow: 0.0,
        material,
    }
}

fn block(low: Vec3, high: Vec3, color: [u8; 3], material: Material) -> Thing {
    let half = (high - low) * 0.5;
    thing(Shape::Box { half }, low + half, color, material)
}

/// The pixel that shows `p`, from the left and from the top.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Inside the picture.
fn pixel(view: &View, p: Vec3) -> [usize; 2] {
    let m = view.matrix(1.0);
    let p = [p.x, p.y, p.z, 1.0];
    let out: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| m[c][r] * p[c]).sum());
    let (x, y) = (out[0] / out[3], out[1] / out[3]);
    assert!(
        x.abs() < 1.0 && y.abs() < 1.0,
        "outside the picture: {x} {y}"
    );
    let size = SIZE as f32;
    [
        ((x + 1.0) / 2.0 * size) as usize,
        ((1.0 - y) / 2.0 * size) as usize,
    ]
}

struct Picture(Vec<u8>);

impl Picture {
    fn at(&self, [x, y]: [usize; 2]) -> [i32; 3] {
        let pixel = (y * SIZE as usize + x) * 4;
        [0, 1, 2].map(|i| i32::from(self.0[pixel + i]))
    }
}

fn draw(gpu: &Gpu, renderer: &mut Renderer, view: &View, things: &[Thing]) -> Picture {
    let canvas = Canvas::new(gpu, [SIZE, SIZE]);
    renderer.draw(gpu, &canvas.frame(), view, things);
    Picture(canvas.read(gpu).unwrap())
}

/// The white furnace: white spheres of every roughness, dielectric and metal, in a world of
/// even grey light, give back that light, neither more nor less. The sun shines from below, so
/// the halves one sees get only the light around.
#[test]
fn white_spheres_of_any_roughness_in_a_grey_world_give_back_its_light() {
    let Some(gpu) = gpu() else { return };
    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
    let world = Cube::new(&gpu, 32, 6, 1);
    world.paint(&gpu, 0, |_| [0.5; 3]);
    renderer.set_environment(&gpu, Some(&world));
    let view = View {
        eye: Vec3::new(0.0, 12.0, 0.01),
        target: Vec3::ZERO,
        angle: 0.9,
        to_sun: -Vec3::Y,
        shadows: 20.0,
        sight: 1000.0,
    };
    let mut spheres = vec![];
    for (i, roughness) in (0u8..).zip([0.0, 0.25, 0.5, 0.75, 1.0]) {
        for (j, metalness) in (0u8..).zip([0.0, 0.5, 1.0]) {
            let at = Vec3::new(f32::from(i) * 1.1 - 2.2, 0.0, f32::from(j) * 1.1 - 1.1);
            let material = Material {
                roughness,
                metalness,
            };
            spheres.push(thing(Shape::Sphere { radius: 0.5 }, at, [255; 3], material));
        }
    }
    let picture = draw(&gpu, &mut renderer, &view, &spheres);
    // Linear 0.5 in sRGB.
    let grey = 188;
    for sphere in &spheres {
        let c = sphere.at.position;
        // The top, and seen at an angle towards the edge.
        for p in [
            c + Vec3::Y * 0.5,
            c + Vec3::new(0.3, 0.38, 0.0),
            c + Vec3::new(0.0, 0.3, 0.4),
        ] {
            let seen = picture.at(pixel(&view, p));
            assert!(
                seen.iter().all(|c| (c - grey).abs() <= 2),
                "{:?} at {p:?}: {seen:?}",
                sphere.material
            );
        }
    }
}

/// A room with a red square on its back wall, and a mirror for a floor. Seen from the open front,
/// the floor shows the square where its mirror image lies, below the floor: a probe with the
/// room's box reflects the wall where it is. Without the probe the floor shows the sky, and with a
/// box too large to say where the walls are it shows another part of the room.
#[test]
fn a_mirror_floor_shows_the_wall_of_its_room_where_it_should() {
    let Some(gpu) = gpu() else { return };
    let grey = [140, 140, 140];
    let plain = Material::PLAIN;
    let square = (Vec3::new(0.6, 0.7, -2.95), Vec3::new(1.6, 1.7, -2.9));
    let things = [
        block(
            Vec3::new(-3.0, -0.1, -3.0),
            Vec3::new(3.0, 0.0, 3.0),
            [255; 3],
            Material::metal(0.0),
        ),
        block(
            Vec3::new(-3.0, 0.0, -3.2),
            Vec3::new(3.0, 3.0, -3.0),
            grey,
            plain,
        ),
        block(
            Vec3::new(-3.2, 0.0, -3.0),
            Vec3::new(-3.0, 3.0, 3.0),
            grey,
            plain,
        ),
        block(
            Vec3::new(3.0, 0.0, -3.0),
            Vec3::new(3.2, 3.0, 3.0),
            grey,
            plain,
        ),
        block(square.0, square.1, [255, 0, 0], plain),
    ];
    let view = View {
        eye: Vec3::new(-0.5, 2.6, 2.8),
        target: Vec3::new(0.3, 0.0, -1.5),
        angle: 1.1,
        to_sun: Vec3::new(0.3, 1.0, 0.6),
        shadows: 10.0,
        sight: 1000.0,
    };
    // The middle of the square, mirrored below the floor.
    let middle = (square.0 + square.1) * 0.5;
    let image = Vec3::new(middle.x, -middle.y, square.1.z);
    let at = pixel(&view, image);
    // The floor is between the eye and the image there.
    let t = view.eye.y / (view.eye.y - image.y);
    let floor = view.eye + (image - view.eye) * t;
    assert!(floor.x.abs() < 3.0 && floor.z.abs() < 3.0, "{floor:?}");
    let room = Probe::room(Vec3::new(-3.0, 0.0, -3.0), Vec3::new(3.0, 3.0, 3.0), 0.05);
    let red = |seen: [i32; 3]| seen[0] > seen[1] + 60 && seen[0] > seen[2] + 60;

    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
    renderer.set_probes(&[room]);
    assert!(renderer.has_stale_probes());
    let with = draw(&gpu, &mut renderer, &view, &things);
    assert!(!renderer.has_stale_probes());
    assert!(red(with.at(at)), "the square: {:?}", with.at(at));
    // The square itself, on the wall.
    assert!(red(
        with.at(pixel(&view, Vec3::new(middle.x, middle.y, square.1.z)))
    ));

    renderer.set_probes(&[]);
    let without = draw(&gpu, &mut renderer, &view, &things);
    assert!(!red(without.at(at)), "the sky: {:?}", without.at(at));

    let far = Probe {
        low: Vec3::new(-300.0, -300.0, -300.0),
        high: Vec3::new(300.0, 300.0, 300.0),
        ..room
    };
    renderer.set_probes(&[far]);
    let unprojected = draw(&gpu, &mut renderer, &view, &things);
    assert!(
        !red(unprojected.at(at)),
        "elsewhere: {:?}",
        unprojected.at(at)
    );
}
