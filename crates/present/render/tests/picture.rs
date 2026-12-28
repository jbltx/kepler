//! Draws real pictures. A machine without a graphics card skips these, and says so.

use kepler_math::{Quat, Transform, Vec3};
use kepler_render::{Canvas, Figure, Gpu, Overlay, Quad, Renderer, Shape, Thing, View};
use std::io::Write;

const SIZE: u32 = 200;

/// From above, with the sun from the right.
const VIEW: View = View {
    eye: Vec3::new(0.0, 10.0, 0.01),
    target: Vec3::ZERO,
    angle: 1.0,
    to_sun: Vec3::new(1.0, 1.0, 0.0),
    shadows: 20.0,
    sight: 1000.0,
};

fn gpu() -> Option<Gpu> {
    match pollster::block_on(Gpu::new()) {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            // `eprintln!` would be hidden, because the test passes.
            let _ = writeln!(std::io::stderr(), "SKIPPED a test that draws: {e}");
            None
        }
    }
}

struct Picture(Vec<u8>);

impl Picture {
    fn draw(gpu: &Gpu, things: &[Thing]) -> Self {
        Self::with_signs(gpu, things, &[])
    }

    fn with_signs(gpu: &Gpu, things: &[Thing], signs: &[Thing]) -> Self {
        Self::with_figures(gpu, things, signs, &[])
    }

    fn with_figures(gpu: &Gpu, things: &[Thing], signs: &[Thing], figures: &[Figure]) -> Self {
        let canvas = Canvas::new(gpu, [SIZE, SIZE]);
        let mut renderer = Renderer::new(gpu, Canvas::FORMAT);
        renderer.draw_with_figures(gpu, &canvas.frame(), &VIEW, things, signs, figures);
        Self(canvas.read(gpu).unwrap())
    }

    /// The color at a place on the ground.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Inside the picture.
    fn at(&self, x: f32, z: f32) -> [i32; 3] {
        let metre = 100.0 / (10.0 * 0.5_f32.tan());
        let (x, y) = ((100.0 + x * metre) as usize, (100.0 + z * metre) as usize);
        let pixel = (y * SIZE as usize + x) * 4;
        [0, 1, 2].map(|i| i32::from(self.0[pixel + i]))
    }

    fn light(&self, x: f32, z: f32) -> i32 {
        self.at(x, z).iter().sum()
    }
}

fn thing(shape: Shape, position: Vec3, color: [u8; 3]) -> Thing {
    Thing {
        shape,
        at: Transform {
            position,
            ..Transform::default()
        },
        color,
        squares: false,
    }
}

fn floor() -> Thing {
    let half = Vec3::new(4.0, 0.5, 4.0);
    thing(Shape::Box { half }, Vec3::Y * -0.5, [200, 200, 200])
}

#[test]
fn a_ball_is_where_it_should_be_and_has_a_shadow() {
    let Some(gpu) = gpu() else { return };
    let ball = thing(Shape::Sphere { radius: 0.5 }, Vec3::Y * 1.5, [220, 30, 30]);
    let empty = Picture::draw(&gpu, &[floor()]);
    let picture = Picture::draw(&gpu, &[ball, floor()]);

    let [red, green, _] = picture.at(0.0, 0.0);
    assert!(red > 2 * green, "a red ball: {red} {green}");
    // The sun is at 45 degrees on the right, so the shadow is as far to the left as the ball is up.
    assert!(picture.light(-1.5, 0.0) < empty.light(-1.5, 0.0) * 3 / 4);
    for (x, z) in [(1.5, 0.0), (0.0, 1.5), (0.0, -1.5), (-3.5, 0.0)] {
        let (with, without) = (picture.light(x, z), empty.light(x, z));
        assert!((with - without).abs() < 6, "{x} {z}: {with} {without}");
    }
    // Beyond the floor is the sky.
    let [red, _, blue] = picture.at(0.0, 5.0);
    assert!(blue > red + 20, "a blue sky: {red} {blue}");
}

#[test]
fn a_capsule_has_its_length_along_its_own_y() {
    let Some(gpu) = gpu() else { return };
    let mut capsule = thing(
        Shape::Capsule {
            half: 1.0,
            radius: 0.3,
        },
        Vec3::Y,
        [30, 200, 30],
    );
    // Lies along X.
    capsule.at.rotation = Quat::from_axis_angle(Vec3::Z, std::f32::consts::FRAC_PI_2);
    let picture = Picture::draw(&gpu, &[capsule]);
    let green = |x, z| {
        let [red, green, _] = picture.at(x, z);
        green > red + 40
    };
    assert!(green(0.0, 0.0) && green(1.2, 0.0) && green(-1.2, 0.0));
    assert!(!green(1.7, 0.0) && !green(0.0, 0.6) && !green(0.0, -0.6));
}

#[test]
fn more_things_than_there_was_room_for() {
    let Some(gpu) = gpu() else { return };
    let far = thing(Shape::Sphere { radius: 0.1 }, Vec3::Y * -100.0, [255, 0, 0]);
    let mut things = vec![far; 5000];
    let ball = thing(Shape::Sphere { radius: 0.5 }, Vec3::ZERO, [220, 30, 30]);
    things.push(ball);
    let [red, green, _] = Picture::draw(&gpu, &things).at(0.0, 0.0);
    assert!(red > 2 * green, "the last one is there: {red} {green}");
}

#[test]
fn a_sign_has_its_own_color_and_no_shadow() {
    let Some(gpu) = gpu() else { return };
    let color = [220, 130, 30];
    let round = Shape::Sphere { radius: 0.5 };
    let flat = Shape::Box {
        half: Vec3::new(0.5, 0.1, 0.5),
    };
    let signs = [
        thing(round, Vec3::Y * 1.5, color),
        thing(flat, Vec3::new(2.0, 0.0, 2.0), color),
        // Below the floor.
        thing(flat, Vec3::new(-2.0, -1.0, 2.0), color),
    ];
    let empty = Picture::draw(&gpu, &[floor()]);
    let picture = Picture::with_signs(&gpu, &[floor()], &signs);
    let is_near = |a: [i32; 3], b: [i32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 8);
    // The lower left of the ball looks away from the sun.
    for (x, z) in [(0.0, 0.0), (-0.4, 0.2), (2.0, 2.0)] {
        let seen = picture.at(x, z);
        assert!(is_near(seen, color.map(i32::from)), "{x} {z}: {seen:?}");
    }
    for (x, z) in [(-1.5, 0.0), (-2.0, 2.0)] {
        assert!(is_near(picture.at(x, z), empty.at(x, z)), "{x} {z}");
    }
}

#[test]
fn quads_cover_the_picture_in_their_order_and_glyphs_cover_what_the_atlas_says() {
    let Some(gpu) = gpu() else { return };
    let canvas = Canvas::new(&gpu, [SIZE, SIZE]);
    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
    renderer.draw(&gpu, &canvas.frame(), &VIEW, &[floor()]);
    let before = canvas.read(&gpu).unwrap();
    let mut overlay = Overlay::new(&gpu, Canvas::FORMAT);
    overlay.resize_atlas(&gpu, [8, 8]);
    assert_eq!(overlay.atlas_size(), [8, 8]);
    // Left half covered, right half not.
    let pixels: Vec<u8> = (0..16).map(|i| if i % 4 < 2 { 255 } else { 0 }).collect();
    overlay.write_atlas(&gpu, [2, 2], [4, 4], &pixels);
    let (at, half) = (2.0 / 8.0, 4.0 / 8.0);
    let quads = [
        Quad::solid([10.0, 10.0, 60.0, 60.0], [255, 0, 0, 255]),
        // Half over the red one, and half seen through.
        Quad::solid([40.0, 10.0, 90.0, 60.0], [0, 0, 255, 128]),
        Quad {
            rect: [100.0, 100.0, 180.0, 180.0],
            uv: [at, at, at + half, at + half],
            color: [255, 255, 255, 255],
        },
        // Dark and not a primary: a rough curve gets it wrong by several steps.
        Quad::solid([10.0, 100.0, 60.0, 150.0], [40, 80, 20, 255]),
    ];
    overlay.draw(&gpu, &canvas.frame(), &quads);
    overlay.draw(&gpu, &canvas.frame(), &[]);
    let picture = canvas.read(&gpu).unwrap();
    let of = |picture: &[u8], x: usize, y: usize| {
        let pixel = (y * SIZE as usize + x) * 4;
        [0, 1, 2].map(|i| i32::from(picture[pixel + i]))
    };
    let at = |x, y| of(&picture, x, y);
    assert_eq!(at(20, 30), [255, 0, 0]);
    let [red, green, blue] = at(50, 30);
    assert!(
        red > 100 && blue > 100 && green < 20,
        "red and blue: {red} {green} {blue}"
    );
    let [red, green, blue] = at(80, 30);
    assert!(
        blue > red + 60 && blue > green + 60,
        "blue over the floor: {red} {green} {blue}"
    );
    assert_eq!(at(120, 140), [255, 255, 255]);
    let dark = at(30, 120);
    assert!(
        dark.iter()
            .zip([40, 80, 20])
            .all(|(a, b)| (a - b).abs() <= 1),
        "a dark color comes back as it went in: {dark:?}"
    );
    assert_eq!(
        at(170, 140),
        of(&before, 170, 140),
        "the atlas covers nothing there"
    );
}

/// A square of its own mesh, seen from above, turned and scaled by its transform.
#[test]
fn a_figure_is_drawn_where_its_transform_puts_it() {
    let Some(gpu) = gpu() else { return };
    let square = Figure {
        at: Transform {
            position: Vec3::new(1.0, 0.5, 0.0),
            rotation: Quat::IDENTITY,
        },
        scale: 2.0,
        // Half a metre wide, facing up.
        positions: vec![
            Vec3::new(-0.25, 0.0, -0.25),
            Vec3::new(-0.25, 0.0, 0.25),
            Vec3::new(0.25, 0.0, 0.25),
            Vec3::new(0.25, 0.0, -0.25),
        ],
        normals: vec![Vec3::Y; 4],
        indices: vec![0, 1, 2, 0, 2, 3].into(),
        color: [30, 30, 220],
    };
    let picture = Picture::with_figures(&gpu, &[floor()], &[], std::slice::from_ref(&square));
    let [r, _, b] = picture.at(1.0, 0.0);
    assert!(b > r + 50, "{:?}", picture.at(1.0, 0.0));
    // Scaled to a metre: 0.4 m from its middle is still on it, 0.6 m isn't.
    assert!(picture.at(1.4, 0.0)[2] > picture.at(1.4, 0.0)[0] + 50);
    let [r, _, b] = picture.at(1.6, 0.0);
    assert!((r - b).abs() < 30, "{:?}", picture.at(1.6, 0.0));
    // Another one after it, in the same frame, with its own vertices.
    let moved = Figure {
        at: Transform {
            position: Vec3::new(-1.5, 0.5, 0.0),
            ..square.at
        },
        ..square.clone()
    };
    let both = Picture::with_figures(&gpu, &[floor()], &[], &[square, moved]);
    assert!(both.at(-1.5, 0.0)[2] > both.at(-1.5, 0.0)[0] + 50);
    assert!(both.at(1.0, 0.0)[2] > both.at(1.0, 0.0)[0] + 50);
}
