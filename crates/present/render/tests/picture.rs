//! Draws real pictures. A machine without a graphics card skips these, and says so.

use kepler_math::{Quat, Transform, Vec3};
use kepler_render::post::{COLOR, NORMALS, Pass, Passes, SURFACE, Stages};
use kepler_render::{
    Beam, Canvas, Figure, Gpu, Light, Material, Overlay, Quad, Renderer, Shape, Texture, Thing,
    View,
};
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
        material: Material::PLAIN,
        glow: 0.0,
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
        ]
        .into(),
        normals: vec![Vec3::Y; 4].into(),
        indices: vec![0, 1, 2, 0, 2, 3].into(),
        color: [30, 30, 220],
        uvs: [].into(),
        ..Figure::default()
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

/// A square of two metres facing up at `x`, with each corner at `uv` of its pictures.
fn tile(x: f32, uv: impl Fn(f32, f32) -> [f32; 2]) -> Figure {
    let corners = [[-1.0, -1.0], [-1.0, 1.0], [1.0, 1.0], [1.0, -1.0]];
    Figure {
        at: Transform {
            position: Vec3::new(x, 0.5, 0.0),
            rotation: Quat::IDENTITY,
        },
        scale: 1.0,
        positions: corners.map(|[x, z]| Vec3::new(x, 0.0, z)).to_vec().into(),
        normals: vec![Vec3::Y; 4].into(),
        indices: vec![0, 1, 2, 0, 2, 3].into(),
        color: [255, 255, 255],
        uvs: corners.map(|[x, z]| uv(x, z)).to_vec().into(),
        ..Figure::default()
    }
}

fn texture(pixels: &[[u8; 4]], width: u32) -> Texture {
    let height = u32::try_from(pixels.len()).unwrap() / width;
    Texture {
        size: [width, height],
        rgba: pixels.concat().into(),
    }
}

#[test]
fn a_figure_shows_its_picture() {
    let Some(gpu) = gpu() else { return };
    // Red on the left half of the picture, blue on the right.
    let square = Figure {
        base_color: Some(texture(&[[255, 0, 0, 255], [0, 0, 255, 255]], 2)),
        ..tile(0.0, |x, z| [(x + 1.0) / 2.0, (z + 1.0) / 2.0])
    };
    let picture = Picture::with_figures(&gpu, &[floor()], &[], &[square]);
    let [r, _, b] = picture.at(-0.7, 0.0);
    assert!(r > b + 80, "red on the left: {:?}", picture.at(-0.7, 0.0));
    let [r, _, b] = picture.at(0.7, 0.0);
    assert!(b > r + 80, "blue on the right: {:?}", picture.at(0.7, 0.0));
}

/// The sun comes from the right, so a normal that leans to the right is lit more. glTF normal
/// maps have X along U and Y against V.
#[test]
fn a_normal_map_turns_the_surface_to_the_sun_or_away() {
    let Some(gpu) = gpu() else { return };
    let lean = |x: u8, y: u8| Some(texture(&[[x, y, 218, 255]], 1));
    type Uv = fn(f32, f32) -> [f32; 2];
    // U to the right, then V to the left, so that against V is to the right.
    let along_u: Uv = |x, z| [(x + 1.0) / 2.0, (z + 1.0) / 2.0];
    let against_v: Uv = |x, z| [(z + 1.0) / 2.0, (1.0 - x) / 2.0];
    for (name, uv, right, left) in [
        ("along u", along_u, lean(218, 128), lean(38, 128)),
        ("against v", against_v, lean(128, 218), lean(128, 38)),
    ] {
        // Grey, so that more light still shows.
        let grey = |x| Figure {
            color: [100; 3],
            ..tile(x, uv)
        };
        let to_sun = Figure {
            normal: right,
            ..grey(-2.0)
        };
        let away = Figure {
            normal: left,
            ..grey(2.0)
        };
        let flat = grey(0.0);
        let picture = Picture::with_figures(&gpu, &[], &[], &[to_sun, flat, away]);
        let (lit, plain, dark) = (
            picture.light(-2.0, 0.0),
            picture.light(0.0, 0.0),
            picture.light(2.0, 0.0),
        );
        // Less sky falls on a leaning surface, so it gains less than it loses.
        assert!(
            lit > plain + 5 && plain > dark + 60,
            "{name}: {lit} {plain} {dark}"
        );
    }
}

/// The vignette of `tests/stages`: a stage from outside the engine, only data and a shader.
const VIGNETTE: [(&str, &str); 2] = [
    (
        "stages/vignette/stage.toml",
        include_str!("stages/vignette/stage.toml"),
    ),
    (
        "stages/vignette/vignette.wgsl",
        include_str!("stages/vignette/vignette.wgsl"),
    ),
];

/// A dark sign turned on the sky, drawn with `samples` and post effects or not: the samples the
/// renderer chose, and how many pixels of its edges are neither the sign nor the sky.
fn edge(gpu: &Gpu, samples: u32, post: bool) -> (u32, usize) {
    let mut sign = thing(
        Shape::Box {
            half: Vec3::new(2.0, 0.1, 2.0),
        },
        Vec3::ZERO,
        [20, 20, 20],
    );
    sign.at.rotation = Quat::from_axis_angle(Vec3::Y, 0.3);
    let canvas = Canvas::new(gpu, [SIZE, SIZE]);
    let mut renderer = Renderer::new(gpu, Canvas::FORMAT);
    let chosen = renderer.set_samples(gpu, samples);
    let passes = Passes::default();
    renderer.set_post(gpu, post.then_some(&passes)).unwrap();
    renderer.draw_with_signs(gpu, &canvas.frame(), &VIEW, &[], &[sign]);
    let picture = canvas.read(gpu).unwrap();
    let pixels: Vec<&[u8]> = picture.chunks(4).collect();
    let middle = (SIZE * SIZE / 2 + SIZE / 2) as usize;
    let (dark, sky) = (pixels[middle], pixels[0]);
    let near = |a: &[u8], b: &[u8]| a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 2);
    let between = pixels
        .iter()
        .filter(|p| !near(p, dark) && !near(p, sky))
        .count();
    (chosen, between)
}

#[test]
fn an_edge_has_more_steps_with_one_sample_than_with_four() {
    let Some(gpu) = gpu() else { return };
    for post in [false, true] {
        let (one, steps) = edge(&gpu, 1, post);
        assert_eq!((one, steps), (1, 0), "with post effects: {post}");
        let (four, smooth) = edge(&gpu, 4, post);
        assert_eq!(four, 4);
        // Four edges of 4 metres, about 70 pixels each: most pixels on them are in between.
        assert!(smooth > 150, "with post effects: {post}: {smooth}");
        // The others as far as the card can, but never more than asked.
        for asked in [2, 8] {
            let (chosen, between) = edge(&gpu, asked, post);
            assert!(chosen <= asked, "{chosen}");
            assert_eq!(between > 0, chosen > 1, "{chosen} {between}");
        }
    }
}

/// The scene of the tests, through `passes`, or without post effects.
fn with_post(gpu: &Gpu, passes: Option<&Passes>) -> Picture {
    let ball = thing(Shape::Sphere { radius: 0.5 }, Vec3::Y * 1.5, [220, 30, 30]);
    let canvas = Canvas::new(gpu, [SIZE, SIZE]);
    let mut renderer = Renderer::new(gpu, Canvas::FORMAT);
    renderer.set_post(gpu, passes).unwrap();
    renderer.draw(gpu, &canvas.frame(), &VIEW, &[ball, floor()]);
    Picture(canvas.read(gpu).unwrap())
}

fn largest_step(a: &Picture, b: &Picture) -> i32 {
    a.0.iter()
        .zip(&b.0)
        .map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs())
        .max()
        .unwrap_or(0)
}

#[test]
fn post_effects_without_stages_change_nothing() {
    let Some(gpu) = gpu() else { return };
    let plain = with_post(&gpu, None);
    let empty = with_post(&gpu, Some(&Passes::default()));
    // Light goes through 16 bits on the way.
    assert!(
        largest_step(&plain, &empty) <= 2,
        "{}",
        largest_step(&plain, &empty)
    );
}

#[test]
fn a_stage_from_outside_plugs_in_with_only_data_and_a_shader() {
    let Some(gpu) = gpu() else { return };
    let stages = Stages::default().with_files(VIGNETTE);
    let passes = stages
        .pipeline("[[stage]]\nuse = \"vignette\"\nstrength = 0.5\n")
        .unwrap();
    let plain = with_post(&gpu, None);
    let dark = with_post(&gpu, Some(&passes));
    // The middle stays, the corners lose half.
    assert!((dark.light(0.0, 0.0) - plain.light(0.0, 0.0)).abs() <= 3);
    let corner = |p: &Picture| {
        let pixel = (2 * SIZE as usize + 2) * 4;
        (0..3).map(|i| i32::from(p.0[pixel + i])).sum::<i32>()
    };
    let (before, after) = (corner(&plain), corner(&dark));
    assert!(
        after < before * 3 / 4 && after > before / 3,
        "{before} {after}"
    );
}

#[test]
fn a_wrong_stage_is_an_error_and_the_picture_has_no_post_effects() {
    let Some(gpu) = gpu() else { return };
    let broken = Stages::default().with_files([
        VIGNETTE[0],
        ("stages/vignette/vignette.wgsl", "fn vignette( {"),
    ]);
    let passes = broken.pipeline("[[stage]]\nuse = \"vignette\"\n").unwrap();
    let canvas = Canvas::new(&gpu, [SIZE, SIZE]);
    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
    let error = renderer
        .set_post(&gpu, Some(&passes))
        .unwrap_err()
        .to_string();
    assert!(
        error.starts_with("post pass `vignette: vignette`"),
        "{error}"
    );
    assert!(!renderer.has_post());
    let ball = thing(Shape::Sphere { radius: 0.5 }, Vec3::Y * 1.5, [220, 30, 30]);
    renderer.draw(&gpu, &canvas.frame(), &VIEW, &[ball, floor()]);
    let picture = Picture(canvas.read(&gpu).unwrap());
    assert_eq!(largest_step(&picture, &with_post(&gpu, None)), 0);
}

/// Shows how much a surface faces up in red, and its depth in metres over 20 in green.
const SHOW_LAYERS: &str = "
@fragment
fn show(in: Varying) -> @location(0) vec4f {
    let up = nearest(n, in.uv, vec2i(0)).y;
    return vec4f(up, nearest(m, in.uv, vec2i(0)).r / 20.0, 0.0, 1.0);
}
";

#[test]
fn stages_get_the_depth_and_normals_of_the_scene() {
    let Some(gpu) = gpu() else { return };
    let mut passes = Passes::default();
    passes.linear_depth("metres");
    passes.pass(
        Pass::new("show", SHOW_LAYERS, "show", COLOR)
            .read("n", NORMALS)
            .read("m", "metres"),
    );
    let picture = with_post(&gpu, Some(&passes));
    let srgb = |linear: f32| (1.055 * linear.powf(1.0 / 2.4) - 0.055) * 255.0;
    #[allow(clippy::cast_possible_truncation)]
    let near = |got: i32, want: f32| (got - want.round() as i32).abs() <= 3;
    // The floor faces up, 10 m below the eye.
    let [up, depth, _] = picture.at(2.0, 2.0);
    assert!(up == 255 && near(depth, srgb(0.5)), "{up} {depth}");
    // The top of the ball, 2 m above the floor.
    let [up, depth, _] = picture.at(0.0, 0.0);
    assert!(up > 250 && near(depth, srgb(0.4)), "{up} {depth}");
    // The side of the ball faces away.
    let [up, _, _] = picture.at(0.55, 0.0);
    assert!(up < 200, "{up}");
}

#[test]
fn a_glowing_sign_changes_nothing_without_post_effects_and_blooms_with_them() {
    let Some(gpu) = gpu() else { return };
    let fire = |glow| Thing {
        glow,
        ..thing(Shape::Sphere { radius: 0.3 }, Vec3::Y, [255, 140, 30])
    };
    let draw = |glow, passes: Option<&Passes>| {
        let canvas = Canvas::new(&gpu, [SIZE, SIZE]);
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        renderer.set_post(&gpu, passes).unwrap();
        // A darker floor than usual, so that the light that bloom adds isn't cut at 1.
        let ground = Thing {
            color: [120; 3],
            ..floor()
        };
        renderer.draw_with_signs(&gpu, &canvas.frame(), &VIEW, &[ground], &[fire(glow)]);
        Picture(canvas.read(&gpu).unwrap())
    };
    assert_eq!(largest_step(&draw(0.0, None), &draw(2.0, None)), 0);
    let bloom = Stages::built_in()
        .pipeline("[[stage]]\nuse = \"bloom\"\nstrength = 0.5\n")
        .unwrap();
    let (plain, glowing) = (draw(0.0, Some(&bloom)), draw(2.0, Some(&bloom)));
    // Next to the ball, on the floor.
    let (before, after) = (plain.light(0.5, 0.0), glowing.light(0.5, 0.0));
    assert!(after > before + 10, "{before} {after}");
    // Far away, nothing.
    assert!((plain.light(3.0, 3.0) - glowing.light(3.0, 3.0)).abs() <= 2);
}

/// Draws with lamps and post passes too.
fn lit(
    gpu: &Gpu,
    things: &[Thing],
    figures: &[Figure],
    lights: &[Light],
    passes: Option<&Passes>,
) -> Picture {
    let canvas = Canvas::new(gpu, [SIZE, SIZE]);
    let mut renderer = Renderer::new(gpu, Canvas::FORMAT);
    renderer.set_post(gpu, passes).unwrap();
    renderer.set_lights(lights);
    renderer.draw_with_figures(gpu, &canvas.frame(), &VIEW, things, &[], figures);
    Picture(canvas.read(gpu).unwrap())
}

#[test]
fn a_lamp_lights_what_is_near_and_a_cone_only_what_is_inside() {
    let Some(gpu) = gpu() else { return };
    let ground = Thing {
        color: [120; 3],
        ..floor()
    };
    let bulb = Light {
        at: Vec3::new(-2.0, 0.5, 0.0),
        color: [255, 40, 40],
        strength: 0.5,
        reach: 2.0,
        beam: Beam::Around,
        shadows: false,
        cookie: None,
    };
    let spot = Light {
        at: Vec3::new(2.0, 1.0, 0.0),
        color: [40, 40, 255],
        strength: 1.0,
        reach: 3.0,
        beam: Beam::Cone {
            toward: -Vec3::Y,
            inner: 0.2,
            outer: 0.3,
        },
        shadows: false,
        cookie: None,
    };
    let dark = lit(&gpu, &[ground], &[], &[], None);
    let both = lit(&gpu, &[ground], &[], &[bulb, spot], None);
    let more = |x, z| {
        let (a, b) = (dark.at(x, z), both.at(x, z));
        [0, 1, 2].map(|i| b[i] - a[i])
    };
    // Under the bulb red, under the spot blue.
    let [r, _, b] = more(-2.0, 0.0);
    assert!(r > 40 && r > b + 30, "{:?}", more(-2.0, 0.0));
    let [r, _, b] = more(2.0, 0.0);
    assert!(b > 40 && b > r + 30, "{:?}", more(2.0, 0.0));
    // Beyond the reach of the bulb, and outside the cone, though nearer to the spot than the
    // bulb's light was.
    assert_eq!(more(-2.0, 2.2), [0; 3]);
    assert_eq!(more(2.0, 0.6), [0; 3]);
    // Nearer is brighter.
    assert!(more(-2.0, 0.0)[0] > more(-2.0, 1.0)[0]);
}

#[test]
fn a_smooth_metal_has_a_small_bright_shine_and_a_rough_one_a_wide_dim_one() {
    let Some(gpu) = gpu() else { return };
    let ball = |material| Thing {
        material,
        ..thing(
            Shape::Sphere { radius: 0.5 },
            Vec3::Y * 1.5,
            [230, 230, 230],
        )
    };
    let smooth = Picture::draw(&gpu, &[ball(Material::metal(0.1)), floor()]);
    let rough = Picture::draw(&gpu, &[ball(Material::metal(0.9)), floor()]);
    // Where the ball faces half way between the sun and the eye, and a bit beside.
    let (shine, beside) = ((0.25, 0.0), (0.25, 0.3));
    let light = |p: &Picture, (x, z): (f32, f32)| p.light(x, z);
    assert!(light(&smooth, shine) > 740, "{}", light(&smooth, shine));
    assert!(
        light(&rough, shine) < light(&smooth, shine) - 100,
        "{} {}",
        light(&rough, shine),
        light(&smooth, shine)
    );
    // The smooth one falls off fast, the rough one keeps much of its light.
    let fall = |p: &Picture| light(p, shine) - light(p, beside);
    assert!(
        fall(&smooth) > 2 * fall(&rough),
        "{} {}",
        fall(&smooth),
        fall(&rough)
    );
}

/// Shows the roughness of each surface in red and its metalness in green.
const SHOW_SURFACE: &str = "
@fragment
fn show(in: Varying) -> @location(0) vec4f {
    let s = nearest(s, in.uv, vec2i(0));
    return vec4f(s.r, s.g, s.a, 1.0);
}
";

#[test]
fn stages_get_the_roughness_and_metalness_of_each_surface_with_its_picture() {
    let Some(gpu) = gpu() else { return };
    let mut passes = Passes::default();
    passes.pass(Pass::new("show", SHOW_SURFACE, "show", COLOR).read("s", SURFACE));
    let ball = Thing {
        material: Material::metal(0.2),
        ..thing(Shape::Sphere { radius: 0.5 }, Vec3::Y * 1.5, [220, 30, 30])
    };
    // Roughness a quarter and metalness a half, times those of the figure.
    let figure = Figure {
        material: Material {
            roughness: 1.0,
            metalness: 0.8,
        },
        surface: Some(texture(&[[0, 64, 128, 255]], 1)),
        ..tile(-2.5, |_, _| [0.5, 0.5])
    };
    let picture = lit(&gpu, &[ball, floor()], &[figure], &[], Some(&passes));
    let srgb = |linear: f32| (1.055 * linear.powf(1.0 / 2.4) - 0.055) * 255.0;
    #[allow(clippy::cast_possible_truncation)]
    let near = |got: [i32; 3], want: [f32; 3]| {
        let want = want.map(|w| if w <= 0.0 { 0 } else { srgb(w).round() as i32 });
        (0..3).all(|i| (got[i] - want[i]).abs() <= 3)
    };
    let check = |x, z, want| {
        let got = picture.at(x, z);
        assert!(near(got, want), "at {x} {z}: {got:?}, not {want:?}");
    };
    check(2.0, 2.0, [0.5, 0.0, 1.0]);
    check(0.0, 0.0, [0.2, 1.0, 1.0]);
    check(-2.5, 0.0, [64.0 / 255.0, 0.8 * 128.0 / 255.0, 1.0]);
    // The sky has no surface.
    check(0.0, 5.0, [0.0; 3]);
}

/// 30 cm above the floor, 6 cm across: a pixel is a third of a millimetre.
const CLOSE: View = View {
    eye: Vec3::new(0.0, 0.3, 0.0001),
    angle: 0.2,
    ..VIEW
};

/// Draws the floor close up, with lamps and post passes.
fn close_up(gpu: &Gpu, ground: Thing, lights: &[Light], passes: Option<&Passes>) -> Picture {
    let canvas = Canvas::new(gpu, [SIZE, SIZE]);
    let mut renderer = Renderer::new(gpu, Canvas::FORMAT);
    renderer.set_post(gpu, passes).unwrap();
    renderer.set_lights(lights);
    renderer.draw(gpu, &canvas.frame(), &CLOSE, &[ground]);
    Picture(canvas.read(gpu).unwrap())
}

#[test]
fn a_narrow_spot_lights_its_middle_from_a_few_millimetres() {
    let Some(gpu) = gpu() else { return };
    let spot = Light {
        at: Vec3::Y * 0.005,
        color: [255; 3],
        strength: 0.01,
        reach: 1.0,
        beam: Beam::Cone {
            toward: -Vec3::Y,
            inner: 0.3,
            outer: 0.4,
        },
        shadows: false,
        cookie: None,
    };
    let ground = Thing {
        color: [60; 3],
        ..floor()
    };
    let draw = |lights: &[Light]| close_up(&gpu, ground, lights, None);
    let middle = |p: &Picture| {
        let pixel = (100 * SIZE as usize + 100) * 4;
        (0..3).map(|i| i32::from(p.0[pixel + i])).sum::<i32>()
    };
    let (dark, lit) = (draw(&[]), draw(&[spot]));
    // The middle is 5 mm along the axis of the cone, so well inside it.
    assert!(
        middle(&lit) > middle(&dark) + 100,
        "{} {}",
        middle(&dark),
        middle(&lit)
    );
}

/// Shows in red whether the light of the scene is a number of at most 2^15, which leaves room to
/// add as much again within 16 bits, and in green whether it is brighter than 1000.
const SHOW_FINITE: &str = "
@fragment
fn show(in: Varying) -> @location(0) vec4f {
    let c = nearest(c, in.uv, vec2i(0)).rgb;
    let finite = all(c == c) && all(abs(c) <= vec3f(32768.0));
    return vec4f(select(0.0, 1.0, finite), select(0.0, 1.0, c.g > 1000.0), 0.0, 1.0);
}
";

#[test]
fn the_shine_of_smooth_metal_under_a_close_lamp_stays_a_finite_number() {
    let Some(gpu) = gpu() else { return };
    let mut passes = Passes::default();
    passes.pass(Pass::new("show", SHOW_FINITE, "show", COLOR).read("c", COLOR));
    let mirror = Thing {
        material: Material::metal(0.0),
        color: [255; 3],
        ..floor()
    };
    // Straight above the middle of the floor, as the eye is.
    let lamp = Light {
        at: Vec3::Y * 0.5,
        color: [255; 3],
        strength: 1.0,
        reach: 5.0,
        beam: Beam::Around,
        shadows: false,
        cookie: None,
    };
    let picture = close_up(&gpu, mirror, &[lamp], Some(&passes));
    // The shine is narrower than a pixel, so look at all of them.
    let pixels = || picture.0.chunks(4);
    let broken = pixels().filter(|p| p[0] != 255).count();
    let brightest = pixels().map(|p| p[1]).max().unwrap_or(0);
    assert!(broken == 0 && brightest == 255, "{broken} {brightest}");
}

/// Red on the left half, blue on the right, opaque. Two pixels each, so that a smooth sampler
/// mixes them only near the middle and the edge.
fn red_blue() -> Texture {
    let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
    texture(&[red, red, blue, blue], 4)
}

/// U from 0 on the left of a [`tile`] to 1 on its right.
fn across(x: f32, z: f32) -> [f32; 2] {
    [(x + 1.0) / 2.0, (z + 1.0) / 2.0]
}

fn reddish([r, g, b]: [i32; 3]) -> bool {
    r > g + 60 && r > b + 60
}

fn bluish([r, g, b]: [i32; 3]) -> bool {
    b > r + 60 && b > g + 30
}

#[test]
fn the_color_of_each_vertex_multiplies_the_figure_s() {
    let Some(gpu) = gpu() else { return };
    let red = Figure {
        colors: vec![[1.0, 0.0, 0.0, 1.0]; 4].into(),
        ..tile(0.0, across)
    };
    let picture = Picture::with_figures(&gpu, &[], &[], &[red]);
    assert!(reddish(picture.at(0.0, 0.0)), "{:?}", picture.at(0.0, 0.0));
}

#[test]
fn a_figure_gives_light_of_its_own() {
    let Some(gpu) = gpu() else { return };
    let black = Figure {
        color: [0; 3],
        ..tile(-2.0, across)
    };
    let glowing = Figure {
        emissive: [1.0, 0.0, 0.0],
        ..black.clone()
    };
    let without = Picture::with_figures(&gpu, &[], &[], std::slice::from_ref(&black));
    assert!(
        without.light(-2.0, 0.0) < 200,
        "{:?}",
        without.at(-2.0, 0.0)
    );
    // The picture of its light multiplies it: only the blue half glows, and only in blue.
    let pictured = Figure {
        emissive: [1.0; 3],
        emissive_map: Some(red_blue()),
        ..tile(2.0, across)
    };
    let pictured = Figure {
        color: [0; 3],
        ..pictured
    };
    let picture = Picture::with_figures(&gpu, &[], &[], &[glowing, pictured]);
    assert!(
        reddish(picture.at(-2.0, 0.0)),
        "{:?}",
        picture.at(-2.0, 0.0)
    );
    assert!(reddish(picture.at(1.3, 0.0)), "{:?}", picture.at(1.3, 0.0));
    assert!(bluish(picture.at(2.7, 0.0)), "{:?}", picture.at(2.7, 0.0));
}

#[test]
fn a_mask_cuts_out_what_is_below_its_cutoff_and_a_blend_shows_what_is_behind() {
    let Some(gpu) = gpu() else { return };
    // Clear on the left half, opaque on the right.
    let (clear, opaque) = ([255, 255, 255, 0], [255; 4]);
    let half = texture(&[clear, clear, opaque, opaque], 4);
    let blue = |x, alpha| Figure {
        color: [20, 20, 230],
        base_color: Some(half.clone()),
        alpha,
        ..tile(x, across)
    };
    let red_floor = thing(
        Shape::Box {
            half: Vec3::new(4.0, 0.5, 4.0),
        },
        Vec3::Y * -0.5,
        [230, 20, 20],
    );
    let figures = [
        blue(-2.5, kepler_render::Alpha::Opaque),
        blue(0.0, kepler_render::Alpha::Mask { cutoff: 0.5 }),
        Figure {
            opacity: 0.5,
            ..blue(2.5, kepler_render::Alpha::Blend)
        },
    ];
    let picture = Picture::with_figures(&gpu, &[red_floor], &[], &figures);
    // Opaque: alpha doesn't show.
    assert!(bluish(picture.at(-3.2, 0.0)), "{:?}", picture.at(-3.2, 0.0));
    // A mask: the floor on the left, the figure on the right.
    assert!(
        reddish(picture.at(-0.6, 0.0)),
        "{:?}",
        picture.at(-0.6, 0.0)
    );
    assert!(bluish(picture.at(0.6, 0.0)), "{:?}", picture.at(0.6, 0.0));
    // A blend: the floor on the left, and half of each on the right.
    assert!(reddish(picture.at(1.9, 0.0)), "{:?}", picture.at(1.9, 0.0));
    let [r, _, b] = picture.at(3.1, 0.0);
    assert!(r > 60 && b > 60, "{:?}", picture.at(3.1, 0.0));
}

#[test]
fn a_mask_cuts_the_same_holes_in_the_shadow() {
    let Some(gpu) = gpu() else { return };
    // Two metres up, from x = -1 to 1: the sun from the right casts it from x = -3 to -1.
    let high = |figure: Figure| Figure {
        at: Transform {
            position: Vec3::new(0.0, 2.0, 0.0),
            rotation: Quat::IDENTITY,
        },
        alpha: kepler_render::Alpha::Mask { cutoff: 0.5 },
        ..figure
    };
    let (clear, opaque) = ([255, 255, 255, 0], [255; 4]);
    let shadow = |figure: Figure| {
        let picture = Picture::with_figures(&gpu, &[floor()], &[], &[high(figure)]);
        [-2.5, -1.5].map(|x| picture.light(x, 0.0))
    };
    let empty = Picture::with_figures(&gpu, &[floor()], &[], &[]);
    let lit = empty.light(-2.5, 0.0);
    assert!((empty.light(-1.5, 0.0) - lit).abs() < 6);
    let dark = |light: i32| light < lit * 3 / 4;
    let bright = |light: i32| (light - lit).abs() < 6;
    // Only the opaque right half of its picture casts.
    let [left, right] = shadow(Figure {
        base_color: Some(texture(&[clear, clear, opaque, opaque], 4)),
        ..tile(0.0, across)
    });
    assert!(bright(left) && dark(right), "{left} {right}, lit {lit}");
    // Nor do vertices clear at the left.
    let edge = |x: f32| if x < 0.0 { 0.0 } else { 1.0 };
    let colored = tile(0.0, across);
    let colors = colored.positions.iter().map(|p| [1.0, 1.0, 1.0, edge(p.x)]);
    let [left, right] = shadow(Figure {
        colors: colors.collect::<Vec<_>>().into(),
        ..colored
    });
    assert!(left > right && dark(right), "{left} {right}, lit {lit}");
    // A material below its cutoff casts nothing.
    let [left, right] = shadow(Figure {
        opacity: 0.2,
        ..tile(0.0, across)
    });
    assert!(bright(left) && bright(right), "{left} {right}, lit {lit}");
}

#[test]
fn the_back_of_a_figure_shows_only_if_it_has_two_sides_and_then_is_lit_as_its_front() {
    let Some(gpu) = gpu() else { return };
    // Facing down, so that the eye above sees its back.
    let down = |x| Figure {
        color: [230, 230, 20],
        normals: vec![-Vec3::Y; 4].into(),
        indices: vec![0, 2, 1, 0, 3, 2].into(),
        ..tile(x, across)
    };
    let both = Figure {
        double_sided: true,
        ..down(1.5)
    };
    let up = Figure {
        color: [230, 230, 20],
        ..tile(-1.5, across)
    };
    let picture = Picture::with_figures(&gpu, &[floor()], &[], &[down(-1.5), both]);
    // The same place facing up.
    let up = Figure {
        at: Transform {
            position: Vec3::new(1.5, 0.5, 0.0),
            ..up.at
        },
        ..up
    };
    let facing = Picture::with_figures(&gpu, &[floor()], &[], &[up]);
    let empty = Picture::with_figures(&gpu, &[floor()], &[], &[]);
    let near = |a: [i32; 3], b: [i32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() <= 4);
    // Its shadow falls on the floor, but the floor isn't yellow where it is.
    let [r, _, b] = picture.at(-1.5, 0.0);
    assert!(b + 40 > r, "one side: {:?}", picture.at(-1.5, 0.0));
    assert!(
        near(picture.at(1.5, 0.0), facing.at(1.5, 0.0)),
        "{:?} {:?}",
        picture.at(1.5, 0.0),
        facing.at(1.5, 0.0)
    );
    assert!(!near(picture.at(1.5, 0.0), empty.at(1.5, 0.0)));
}

#[test]
fn a_picture_is_read_with_its_transform_its_uv_set_and_its_sampler() {
    use kepler_render::{Filter, Sampling, Samplings, Wrap};
    let Some(gpu) = gpu() else { return };
    let read = |x, sampling: Sampling| Figure {
        base_color: Some(red_blue()),
        uvs1: vec![[0.75, 0.5]; 4].into(),
        sampling: Samplings {
            base_color: sampling,
            ..Samplings::default()
        },
        ..tile(x, across)
    };
    // Moved half a picture: blue on the left, red on the right.
    let moved = read(
        -3.0,
        Sampling {
            transform: [1.0, 0.0, 0.5, 0.0, 1.0, 0.0],
            ..Sampling::default()
        },
    );
    // The second UVs are on the blue half everywhere.
    let second = read(
        -0.5,
        Sampling {
            set: 1,
            ..Sampling::default()
        },
    );
    // From -1 to 2 across: beyond the picture on the right it is its blue edge, not red again.
    let wide = |x, wrap| Figure {
        uvs: [[-1.0, 0.5], [-1.0, 0.5], [2.0, 0.5], [2.0, 0.5]].into(),
        ..read(
            x,
            Sampling {
                wrap: [wrap; 2],
                ..Sampling::default()
            },
        )
    };
    let picture = Picture::with_figures(&gpu, &[], &[], &[moved, second, wide(2.0, Wrap::Clamp)]);
    assert!(bluish(picture.at(-3.6, 0.0)), "{:?}", picture.at(-3.6, 0.0));
    assert!(
        reddish(picture.at(-2.4, 0.0)),
        "{:?}",
        picture.at(-2.4, 0.0)
    );
    assert!(bluish(picture.at(-1.2, 0.0)), "{:?}", picture.at(-1.2, 0.0));
    // U is 1.4 there, as the tile is nearer the eye than the ground: the edge when clamped, and
    // red when repeated.
    assert!(bluish(picture.at(2.75, 0.0)), "{:?}", picture.at(2.75, 0.0));
    let repeated = Picture::with_figures(&gpu, &[], &[], &[wide(2.0, Wrap::Repeat)]);
    assert!(
        reddish(repeated.at(2.75, 0.0)),
        "{:?}",
        repeated.at(2.75, 0.0)
    );
    // Near the middle, a smooth sampler mixes the two halves and the nearest pixel doesn't.
    let middle = |magnify| Figure {
        uvs: vec![[0.45, 0.5]; 4].into(),
        ..read(
            0.0,
            Sampling {
                magnify,
                ..Sampling::default()
            },
        )
    };
    let smooth = Picture::with_figures(&gpu, &[], &[], &[middle(Filter::Linear)]);
    let sharp = Picture::with_figures(&gpu, &[], &[], &[middle(Filter::Nearest)]);
    let [r, _, b] = smooth.at(0.0, 0.0);
    assert!(r > 60 && b > 60, "{:?}", smooth.at(0.0, 0.0));
    assert!(reddish(sharp.at(0.0, 0.0)), "{:?}", sharp.at(0.0, 0.0));
}

#[test]
fn occlusion_hides_the_light_from_all_around_as_much_as_its_strength() {
    use kepler_render::{Sampling, Samplings};
    let Some(gpu) = gpu() else { return };
    // Lit only by the light around: the sun is below the ground.
    let view = View {
        to_sun: -Vec3::Y,
        ..VIEW
    };
    let occluded = |x, strength| Figure {
        occlusion: Some(texture(&[[0, 0, 0, 255]], 1)),
        sampling: Samplings {
            occlusion: Sampling {
                strength,
                ..Sampling::default()
            },
            ..Samplings::default()
        },
        ..tile(x, across)
    };
    let figures = [occluded(-2.5, 1.0), occluded(0.0, 0.5), tile(2.5, across)];
    let canvas = Canvas::new(&gpu, [SIZE, SIZE]);
    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
    renderer.draw_with_figures(&gpu, &canvas.frame(), &view, &[], &[], &figures);
    let picture = Picture(canvas.read(&gpu).unwrap());
    let (none, half, all) = (
        picture.light(-2.5, 0.0),
        picture.light(0.0, 0.0),
        picture.light(2.5, 0.0),
    );
    assert!(
        none < 20 && none < half && half + 20 < all,
        "{none} {half} {all}"
    );
}

#[test]
fn lines_and_points_without_normals_show_their_color_unlit() {
    use kepler_render::Topology;
    let Some(gpu) = gpu() else { return };
    // A line or a point every centimetre over a square metre: closer than the pixels.
    let grid: Vec<Vec3> = (0..100)
        .flat_map(|i| {
            #[allow(clippy::cast_precision_loss)]
            let z = i as f32 / 100.0 - 0.5;
            [Vec3::new(-0.5, 0.0, z), Vec3::new(0.5, 0.0, z)]
        })
        .collect();
    let count = u32::try_from(grid.len()).unwrap();
    let lines = Figure {
        at: Transform {
            position: Vec3::new(-1.5, 0.5, 0.0),
            rotation: Quat::IDENTITY,
        },
        normals: vec![Vec3::ZERO; grid.len()].into(),
        positions: grid.into(),
        indices: (0..count).collect(),
        topology: Topology::Lines,
        color: [200, 30, 30],
        ..Figure::default()
    };
    let points: Vec<Vec3> = (0..100 * 100)
        .map(|i| {
            #[allow(clippy::cast_precision_loss)]
            let (x, z) = (
                (i % 100) as f32 / 100.0 - 0.5,
                (i / 100) as f32 / 100.0 - 0.5,
            );
            Vec3::new(x, 0.0, z)
        })
        .collect();
    let points = Figure {
        at: Transform {
            position: Vec3::new(1.5, 0.5, 0.0),
            rotation: Quat::IDENTITY,
        },
        normals: vec![Vec3::ZERO; points.len()].into(),
        indices: (0..u32::try_from(points.len()).unwrap()).collect(),
        positions: points.into(),
        topology: Topology::Points,
        color: [30, 30, 200],
        ..Figure::default()
    };
    let picture = Picture::with_figures(&gpu, &[], &[], &[lines, points]);
    // Unlit: the color as it is, neither shaded nor lit by the sun.
    let near = |got: [i32; 3], want: [i32; 3]| (0..3).all(|i| (got[i] - want[i]).abs() <= 25);
    assert!(
        near(picture.at(-1.5, 0.0), [200, 30, 30]),
        "{:?}",
        picture.at(-1.5, 0.0)
    );
    assert!(
        near(picture.at(1.5, 0.0), [30, 30, 200]),
        "{:?}",
        picture.at(1.5, 0.0)
    );
}

/// A panel 1 m up, seen from above, that shines up or down, with shadows. Shown, it glows where
/// it faces the eye and is dark from behind. It casts no shadow: not from the sun, whose shadow
/// of it would fall a metre to the left, nor from itself, which would hide all it lights.
#[test]
fn a_light_that_shows_glows_and_casts_no_shadow() {
    let Some(gpu) = gpu() else { return };
    let ground = Thing {
        color: [120; 3],
        ..floor()
    };
    let panel = |toward: Vec3, visible| Light {
        at: Vec3::Y,
        color: [255, 200, 150],
        strength: 0.3,
        reach: 4.0,
        beam: Beam::Rectangle {
            toward,
            across: Vec3::X,
            size: [0.8, 0.8],
            visible,
        },
        shadows: true,
        cookie: None,
    };
    let draw = |light| lit(&gpu, &[ground], &[], &[light], None);
    // Off, the panel isn't drawn.
    let up = draw(panel(Vec3::Y, false));
    let ground_only = lit(&gpu, &[ground], &[], &[], None);
    assert_eq!(up.at(0.0, 0.0), ground_only.at(0.0, 0.0));
    let shown = draw(panel(Vec3::Y, true));
    // Its radiance is far beyond what a picture without tone mapping holds.
    assert!(
        shown.at(0.0, 0.0).iter().all(|&c| c > 250),
        "{:?}",
        shown.at(0.0, 0.0)
    );
    assert!(ground_only.light(0.0, 0.0) < 3 * 200);
    let down = draw(panel(-Vec3::Y, false));
    let back = draw(panel(-Vec3::Y, true));
    // Its back is dark, lit by the sun and the sky alone.
    assert!(
        back.light(0.0, 0.0) < down.light(0.0, 0.0) / 2,
        "{:?} {:?}",
        back.at(0.0, 0.0),
        down.at(0.0, 0.0)
    );
    // Out of the panel's way, the ground is as lit as without it: by the panel, and in the sun.
    for (x, z) in [
        (-1.0, 0.0),
        (-1.3, 0.3),
        (1.0, 1.0),
        (0.0, -1.2),
        (-2.0, -1.0),
    ] {
        for (with, without) in [(&back, &down), (&shown, &up)] {
            let (a, b) = (with.light(x, z), without.light(x, z));
            assert!((a - b).abs() <= 6, "{x} {z}: {a} {b}");
        }
    }
    // The panel facing down lights the ground below it.
    assert!(down.light(-1.0, 0.0) > ground_only.light(-1.0, 0.0) + 20);
}
