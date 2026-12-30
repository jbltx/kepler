use super::*;
use crate::{Canvas, Gpu, Material, Renderer, Shape, Texture, Thing};
use kepler_math::{Quat, Transform};
use wgpu::util::DeviceExt;

const VIEW: View = View {
    eye: Vec3::new(0.0, 9.0, 9.0),
    target: Vec3::ZERO,
    angle: 1.0,
    to_sun: Vec3::new(1.0, 0.9, 0.6),
    shadows: 20.0,
    sight: 1000.0,
};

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

fn light(at: Vec3, beam: Beam) -> Light {
    Light {
        at,
        color: [255; 3],
        strength: 4.0,
        reach: 8.0,
        beam,
        shadows: true,
        cookie: None,
    }
}

const SPOT: Beam = Beam::Cone {
    toward: Vec3::new(0.0, -1.0, 0.0),
    inner: 0.4,
    outer: 0.6,
};

/// Where `m` puts `p`: x, y and depth, and w.
fn project(m: &Matrix, p: Vec3) -> ([f32; 3], f32) {
    let p = [p.x, p.y, p.z, 1.0];
    let out: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| m[c][r] * p[c]).sum());
    ([out[0] / out[3], out[1] / out[3], out[2] / out[3]], out[3])
}

/// Bulbs, spots narrow and wide, and parallel lights, some without shadows, around the view.
fn scattered(count: usize, random: &mut Random) -> Vec<Light> {
    (0..count)
        .map(|i| {
            let at = Vec3::new(
                random.between(-30.0, 30.0),
                random.between(0.0, 8.0),
                random.between(-40.0, 20.0),
            );
            let beam = match i % 7 {
                0 => Beam::Parallel {
                    toward: random.way(),
                },
                1 | 2 => Beam::Around,
                3 => Beam::Cone {
                    toward: random.way(),
                    inner: 0.8,
                    outer: 1.6,
                },
                _ => Beam::Cone {
                    toward: random.way(),
                    inner: 0.1,
                    outer: random.between(0.1, 1.2),
                },
            };
            Light {
                reach: random.between(0.5, 12.0),
                shadows: i % 5 != 4,
                cookie: (i % 3 == 0).then_some(u16::try_from(i % 10).unwrap()),
                ..light(at, beam)
            }
        })
        .collect()
}

#[test]
fn tiles_never_overlap_and_stay_inside_the_budget() {
    let mut random = Random(3);
    for (n, budget) in [
        (0, ShadowBudget::default()),
        (40, ShadowBudget::default()),
        (300, ShadowBudget::default()),
        (
            300,
            ShadowBudget {
                views: 256,
                pages: 1,
            },
        ),
        (
            300,
            ShadowBudget {
                views: 256,
                pages: 3,
            },
        ),
        (300, ShadowBudget { views: 9, pages: 8 }),
        (300, ShadowBudget { views: 0, pages: 0 }),
        (
            300,
            ShadowBudget {
                views: 9999,
                pages: 99,
            },
        ),
    ] {
        let lights = scattered(n, &mut random);
        let plan = Plan::new(&VIEW, 1.5, &lights, budget);
        let budget = budget.clamped();
        let tiles = plan.tiles();
        assert!(tiles.len() <= budget.views, "{budget:?}");
        for (i, a) in tiles.iter().enumerate() {
            assert!(a.page < budget.pages, "{a:?}");
            assert!(a.x + a.size <= ATLAS && a.y + a.size <= ATLAS, "{a:?}");
            assert!(a.size.is_power_of_two() && (SMALLEST..=LARGEST).contains(&a.size));
            assert_eq!((a.x % a.size, a.y % a.size), (0, 0), "{a:?}");
            for b in &tiles[i + 1..] {
                let apart = a.page != b.page
                    || a.x + a.size <= b.x
                    || b.x + b.size <= a.x
                    || a.y + a.size <= b.y
                    || b.y + b.size <= a.y;
                assert!(apart, "{a:?} and {b:?}");
            }
        }
        // Every view drawn has its tile, and a view without one only places a cookie.
        let drawn: Vec<usize> = plan.drawn.iter().map(|&(v, _)| v).collect();
        for (v, view) in plan.views.iter().enumerate() {
            assert_eq!(view.page >= 0, drawn.contains(&v), "{v}");
        }
        // Many lights fill the budget: its views, or its pages.
        if n == 300 && budget.views <= 40 {
            assert_eq!(tiles.len(), budget.views, "{budget:?}");
        }
        if n == 300 && budget.views == MOST_VIEWS {
            let area: u64 = tiles.iter().map(|t| u64::from(t.size).pow(2)).sum();
            let room = u64::from(budget.pages) * u64::from(ATLAS).pow(2);
            assert!(area * 4 > room * 3, "{area} of {room}, {budget:?}");
        }
    }
}

#[test]
fn the_sun_comes_first_then_parallel_lights_then_the_largest_lamps() {
    let near = light(VIEW.target + Vec3::Y, Beam::Around);
    let far = Light {
        reach: 3.0,
        ..light(VIEW.target - Vec3::Z * 20.0, Beam::Around)
    };
    let spot = light(VIEW.target + Vec3::X * 3.0, SPOT);
    let moon = light(Vec3::ZERO, Beam::Parallel { toward: -Vec3::Y });
    let lights = [far, spot, near, moon];
    let roomy = ShadowBudget {
        views: 40,
        pages: 4,
    };
    let plan = Plan::new(&VIEW, 1.5, &lights, roomy);
    assert!(plan.sun_casts());
    assert_eq!(plan.casting(), [3, 2, 1, 0]);
    assert_eq!(plan.sun_tiles().len(), CASCADES);
    assert!(plan.sun_tiles().iter().all(|t| t.size == LARGEST));
    assert_eq!(plan.tiles_of(3).len(), CASCADES);
    assert_eq!(plan.tiles_of(2).len(), 6);
    assert_eq!(plan.tiles_of(1).len(), 1);
    // The near bulb looks larger than the far one, so it gets larger tiles.
    assert!(plan.tiles_of(2)[0].size > plan.tiles_of(0)[0].size);
    assert_eq!(plan.tiles().len(), 4 + 4 + 6 + 1 + 6);
    // Nine views: the sun, then the spot fits but neither bulb nor the moon do.
    let small = Plan::new(&VIEW, 1.5, &lights, ShadowBudget { views: 5, pages: 2 });
    assert_eq!(small.casting(), [1]);
    assert!(small.sun_casts());
    assert!(small.tiles_of(3).is_empty() && small.tiles_of(2).is_empty());
    // A view without a sun puts the moon first.
    let dark = View {
        to_sun: Vec3::ZERO,
        ..VIEW
    };
    let plan = Plan::new(&dark, 1.5, &lights, ShadowBudget { views: 4, pages: 1 });
    assert!(!plan.sun_casts());
    assert_eq!(plan.casting(), [3]);
    // So does a sun below the horizon.
    let night = View {
        to_sun: Vec3::new(0.3, -1.0, 0.0),
        ..VIEW
    };
    let plan = Plan::new(&night, 1.5, &lights, ShadowBudget { views: 4, pages: 1 });
    assert!(!plan.sun_casts());
    // Without shadows, or giving no light, a light casts none.
    let quiet = [
        Light {
            shadows: false,
            ..near
        },
        Light {
            strength: 0.0,
            ..near
        },
    ];
    let plan = Plan::new(&VIEW, 1.5, &quiet, ShadowBudget::default());
    assert!(plan.casting().is_empty());
}

#[test]
fn when_the_pages_are_full_the_last_lights_get_smaller_tiles_first() {
    // Bulbs near the eye, each wanting 512.
    #[allow(clippy::cast_precision_loss)] // Small numbers.
    let lights: Vec<Light> = (0..6)
        .map(|i| light(VIEW.eye + Vec3::X * (i as f32 * 0.1 - 3.0), Beam::Around))
        .collect();
    let roomy = Plan::new(
        &VIEW,
        1.5,
        &lights,
        ShadowBudget {
            views: 64,
            pages: 8,
        },
    );
    assert!(roomy.tiles()[4..].iter().all(|t| t.size == LARGEST / 2));
    // One page: the sun takes it all at full size, so the bulbs shrink to the smallest first.
    let tight = Plan::new(
        &VIEW,
        1.5,
        &lights,
        ShadowBudget {
            views: 64,
            pages: 1,
        },
    );
    let sizes: Vec<u32> = tight.tiles().iter().map(|t| t.size).collect();
    let area: u64 = sizes.iter().map(|&s| u64::from(s).pow(2)).sum();
    assert!(area <= u64::from(ATLAS).pow(2));
    assert_eq!(tight.casting().len(), 6, "{sizes:?}");
    let sun = tight.sun_tiles();
    let first = tight.tiles_of(tight.casting()[0])[0].size;
    let last = tight.tiles_of(tight.casting()[5])[0].size;
    assert!(sun[0].size >= first && first >= last, "{sizes:?}");
    assert!(sun[0].size < LARGEST, "the sun gave up some too: {sizes:?}");
}

#[test]
fn lamps_the_view_cannot_see_cast_no_shadows() {
    let behind = light(VIEW.eye + Vec3::new(0.0, 5.0, 10.0), Beam::Around);
    let beside = light(VIEW.target + Vec3::X * 60.0, Beam::Around);
    // Its centre is outside, but its reach comes in.
    let edge = Light {
        reach: 50.0,
        ..beside
    };
    let lights = [behind, beside, edge];
    let plan = Plan::new(&VIEW, 1.5, &lights, ShadowBudget::default());
    assert_eq!(plan.casting(), [2]);
}

/// The corners of the part of the view from `near` to `far`.
fn corners(view: &View, aspect: f32, near: f32, far: f32) -> Vec<Vec3> {
    let ((right, up, back), [w, h]) = view.frame(aspect);
    let mut all = vec![];
    for depth in [near, far] {
        for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            all.push(view.eye + (right * (x * w) + up * (y * h) - back) * depth);
        }
    }
    all
}

#[test]
fn each_cascade_holds_its_share_of_the_view() {
    let mut random = Random(9);
    for _ in 0..50 {
        let view = View {
            eye: Vec3::new(
                random.between(-50.0, 50.0),
                random.between(1.0, 30.0),
                random.between(-50.0, 50.0),
            ),
            target: Vec3::new(random.between(-5.0, 5.0), 0.0, random.between(-5.0, 5.0)),
            angle: random.between(0.3, 1.8),
            // Above the horizon, where the sun casts.
            to_sun: {
                let w = random.way();
                Vec3::new(w.x, w.y.abs().max(0.05), w.z)
            },
            shadows: random.between(5.0, 80.0),
            ..VIEW
        };
        let aspect = random.between(0.5, 2.5);
        let plan = Plan::new(&view, aspect, &[], ShadowBudget::default());
        let splits = splits(&view);
        assert!(splits.windows(2).all(|w| w[0] < w[1]));
        let reach = (view.eye - view.target).length() + view.shadows;
        assert!((splits[CASCADES - 1] - reach).abs() < reach * 1e-5);
        for c in 0..CASCADES {
            let v = &plan.views[plan.sun as usize + c];
            let near = if c == 0 { NEAR } else { splits[c - 1] };
            assert_eq!(v.far, splits[c]);
            for p in corners(&view, aspect, near, v.far) {
                let ([x, y, z], _) = project(&v.from_world, p);
                let core = 1.0 / v.widen + 1e-4;
                assert!(x.abs() <= core && y.abs() <= core, "{c}: {x} {y}");
                assert!(z > 0.0 && z < 1.0, "{c}: {z}");
                // Above it toward the sun, things still cast into it.
                let ([_, _, above], _) = project(
                    &v.from_world,
                    p + view.to_sun.normalized().unwrap() * near.max(1.0),
                );
                assert!(above > 0.0, "{c}: {above}");
            }
        }
    }
}

/// The number that makes cascades stable: as the eye moves, a point of the world stays at the
/// same place inside its texel, and as it turns, texels keep their size.
#[test]
fn cascades_move_in_whole_texels_and_keep_their_size_as_the_view_turns() {
    let mut random = Random(4);
    let point = Vec3::new(1.3, 0.2, -2.7);
    let texel_of = |view: &View, c: usize| {
        let plan = Plan::new(view, 1.5, &[], ShadowBudget::default());
        let v = plan.views[plan.sun as usize + c];
        let t = plan.drawn[plan.sun as usize + c].1;
        let ([x, y, _], _) = project(&v.from_world, point);
        // In texels of its tile.
        let half = t.size as f32 / 2.0;
        (v.texel, [x * half, y * half])
    };
    for c in 0..CASCADES {
        let (texel, first) = texel_of(&VIEW, c);
        let mut moved = 0;
        for _ in 0..40 {
            let step = random.way() * random.between(0.0, 0.5);
            let view = View {
                eye: VIEW.eye + step,
                target: VIEW.target + step,
                ..VIEW
            };
            let (t, there) = texel_of(&view, c);
            assert!(
                (t - texel).abs() <= texel * 1e-5,
                "{c}: {t} against {texel}"
            );
            for i in 0..2 {
                let shift = there[i] - first[i];
                assert!(
                    (shift - shift.round()).abs() < 0.02,
                    "{c}: moved {shift} texels"
                );
                moved += usize::from(shift.round() != 0.0);
            }
            // Turned: the same size.
            let turned = View {
                target: VIEW.eye
                    + Quat::from_axis_angle(random.way(), random.between(-3.0, 3.0))
                        .rotate(VIEW.target - VIEW.eye),
                ..VIEW
            };
            assert!((texel_of(&turned, c).0 - texel).abs() <= texel * 1e-5);
        }
        assert!(moved > 0, "{c}: the map follows the view");
    }
}

/// As `face_toward` in shadow.wgsl.
fn face_toward(way: Vec3) -> usize {
    let a = Vec3::new(way.x.abs(), way.y.abs(), way.z.abs());
    if a.x >= a.y && a.x >= a.z {
        usize::from(way.x < 0.0)
    } else if a.y >= a.z {
        2 + usize::from(way.y < 0.0)
    } else {
        4 + usize::from(way.z < 0.0)
    }
}

#[test]
fn a_point_is_inside_the_face_of_the_cube_that_the_shader_picks() {
    let mut random = Random(5);
    let bulb = light(Vec3::new(1.0, 2.0, -3.0), Beam::Around);
    let plan = Plan::new(&VIEW, 1.5, &[bulb], ShadowBudget::default());
    let first = plan.shadows[0];
    assert_ne!(first & CUBE, 0);
    let first = (first & !CUBE) as usize;
    for _ in 0..20_000 {
        let way = random.way();
        let distance = random.between(bulb.reach / 50.0, bulb.reach * 0.999);
        let v = &plan.views[first + face_toward(way)];
        let ([x, y, z], w) = project(&v.from_world, bulb.at + way * distance);
        let core = 1.0 / v.widen + 1e-5;
        assert!(x.abs() <= core && y.abs() <= core, "{way:?}: {x} {y}");
        assert!(z > 0.0 && z < 1.0, "{way:?} at {distance}: {z}");
        // A texel there, in metres, as the shader works it out.
        assert!((w - way.dot(FACES[face_toward(way)][2]) * distance).abs() < 1e-3);
    }
    // Nearer depth for nearer points along the same way.
    let v = &plan.views[first + 3];
    let depth = |d: f32| project(&v.from_world, bulb.at - Vec3::Y * d).0[2];
    assert!(depth(1.0) < depth(2.0) && depth(2.0) < depth(7.0));
}

/// As `lifted` in shadow.wgsl.
fn lifted(world: Vec3, normal: Vec3, to_light: Vec3, texel: f32) -> Vec3 {
    let slope = 1.0 - normal.dot(to_light).max(0.0);
    world + normal * (texel * (1.0 + 2.0 * slope))
}

/// Where a bulb's cube puts the points of [`seam_cases`].
const SEAM_BULB: Vec3 = Vec3::new(1.0, 2.0, -3.0);

/// The six views of a cube around [`SEAM_BULB`], each in a tile of [`SMALLEST`] texels: the
/// coarsest, which lifts a point the most.
fn seam_views() -> Vec<ShadowView> {
    let kind = Kind::Cube {
        at: SEAM_BULB,
        reach: 8.0,
    };
    let side = u64::from(SMALLEST);
    (0..6)
        .map(|v| {
            view_of(
                kind,
                v,
                Some(tile(v as u64 * side * side, SMALLEST)),
                &VIEW,
                1.5,
            )
        })
        .collect()
}

/// Points just inside an edge of a face of the cube around [`SEAM_BULB`], with the normal of
/// their surface: one that faces the face's axis, one that faces the other, and the same two
/// lit at a grazing angle, which lifts them the most.
fn seam_cases() -> Vec<(Vec3, Vec3)> {
    let axes = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
    let mut cases = vec![];
    for a in axes {
        for b in axes.into_iter().filter(|b| a.dot(*b) == 0.0) {
            let c = a.cross(b);
            let normals = [
                -a,
                -b,
                (c - a * 0.15).normalized().unwrap(),
                (c - b * 0.15).normalized().unwrap(),
            ];
            for distance in [0.5, 2.0, 5.0] {
                for step in 0..200u8 {
                    let away = (a + b * (0.95 + 0.05 * f32::from(step) / 200.0)) * distance;
                    cases.extend(normals.map(|n| (SEAM_BULB + away, n)));
                }
            }
        }
    }
    cases
}

/// The point a cube looks up for `world`, and its face, as `lamp_through` in shadow.wgsl.
fn cube_start(views: &[ShadowView], world: Vec3, normal: Vec3) -> (Vec3, usize) {
    let away = world - SEAM_BULB;
    let w = away.x.abs().max(away.y.abs()).max(away.z.abs());
    let to_light = (-away).normalized().unwrap();
    let start = lifted(world, normal, to_light, views[0].texel * w);
    (start, face_toward(start - SEAM_BULB))
}

#[test]
fn a_lifted_point_is_inside_the_face_of_the_cube_that_the_shader_picks() {
    let views = seam_views();
    assert!(views.iter().all(|v| v.texel == views[0].texel));
    let inside = |v: &ShadowView, p: Vec3| {
        let ([x, y, z], _) = project(&v.from_world, p);
        let core = 1.0 / v.widen + 1e-5;
        x.abs() <= core && y.abs() <= core && z > 0.0 && z < 1.0
    };
    for (world, normal) in seam_cases() {
        let (start, face) = cube_start(&views, world, normal);
        assert!(inside(&views[face], start), "{world:?} {normal:?}");
    }
    // From #621: lifted again by the texel of the face it picks, this point leaves that face.
    let world = SEAM_BULB + Vec3::new(1.0, 0.975, 0.0);
    let (start, face) = cube_start(&views, world, -Vec3::X);
    assert_eq!(face, 2);
    let v = &views[face];
    let to_light = (SEAM_BULB - world).normalized().unwrap();
    let again = lifted(world, -Vec3::X, to_light, perspective_texel(v, world));
    assert!(inside(v, start) && !inside(v, again));
}

#[test]
fn a_spot_sees_its_whole_cone_and_a_wide_one_casts_as_a_bulb() {
    let mut random = Random(6);
    for outer in [0.05, 0.3, 0.8, 1.2, WIDEST_SPOT] {
        let toward = random.way();
        let spot = light(
            Vec3::new(0.0, 3.0, 0.0),
            Beam::Cone {
                toward,
                inner: 0.0,
                outer,
            },
        );
        let plan = Plan::new(&VIEW, 1.5, &[spot], ShadowBudget::default());
        assert_eq!(plan.shadows[0] & CUBE, 0, "{outer}");
        let v = &plan.views[plan.shadows[0] as usize];
        let (right, up, _) = axes(-toward);
        for k in 0..64 {
            #[allow(clippy::cast_precision_loss)] // Small numbers.
            let around = k as f32 / 64.0 * std::f32::consts::TAU;
            let side = right * around.cos() + up * around.sin();
            let edge = toward * outer.cos() + side * outer.sin();
            let ([x, y, z], _) = project(&v.from_world, spot.at + edge * (spot.reach * 0.9));
            let core = 1.0 / v.widen + 1e-4;
            assert!(x.abs() <= core && y.abs() <= core, "{outer}: {x} {y}");
            assert!(z > 0.0 && z < 1.0);
        }
    }
    let wide = light(
        Vec3::ZERO,
        Beam::Cone {
            toward: -Vec3::Y,
            inner: 1.0,
            outer: WIDEST_SPOT + 0.01,
        },
    );
    let plan = Plan::new(&VIEW, 1.5, &[wide], ShadowBudget::default());
    assert_ne!(plan.shadows[0] & CUBE, 0);
    assert_eq!(plan.tiles_of(0).len(), 6);
}

#[test]
fn a_spot_with_a_cookie_has_a_view_also_without_shadows() {
    let cookie = |shadows, cookie, beam| Light {
        shadows,
        cookie,
        ..light(Vec3::Y * 2.0, beam)
    };
    let lights = [
        cookie(false, Some(2), SPOT),
        cookie(true, Some(1), SPOT),
        // Beyond the cookies there are, and on a bulb: none.
        cookie(false, Some(u16::try_from(COOKIES).unwrap()), SPOT),
        cookie(false, Some(0), Beam::Around),
    ];
    let plan = Plan::new(&VIEW, 1.5, &lights, ShadowBudget::default());
    assert_eq!(plan.cookies, [2, 1, NONE, NONE]);
    assert_eq!(plan.casting(), [1]);
    let only = &plan.views[plan.shadows[0] as usize];
    assert_eq!((only.page, only.widen), (-1, 1.0));
    assert_eq!((plan.shadows[2], plan.shadows[3]), (NONE, NONE));
    let mut lamps = crate::light::lamps(&lights, VIEW.eye).0;
    plan.apply(&mut lamps);
    assert_eq!(lamps[0].cookie, 2);
    assert_eq!(lamps[1].shadow, plan.shadows[1]);
}

#[test]
fn a_cookie_is_scaled_to_its_size_and_keeps_its_corners() {
    let picture = Texture {
        size: [2, 2],
        rgba: vec![
            255, 0, 0, 255, 0, 255, 0, 255, //
            0, 0, 255, 255, 255, 255, 255, 255,
        ]
        .into(),
    };
    let scaled = cookie(&picture);
    let side = COOKIE_SIZE as usize;
    assert_eq!(scaled.len(), side * side * 4);
    let at = |x: usize, y: usize| &scaled[(y * side + x) * 4..(y * side + x) * 4 + 4];
    assert_eq!(at(0, 0), [255, 0, 0, 255]);
    assert_eq!(at(side - 1, 0), [0, 255, 0, 255]);
    assert_eq!(at(0, side - 1), [0, 0, 255, 255]);
    assert_eq!(at(side - 1, side - 1), [255; 4]);
    // Halfway, half of each.
    assert_eq!(at(side / 2, 0)[0], 127);
    // A picture with too few bytes is white.
    let broken = Texture {
        size: [4, 4],
        rgba: vec![0; 3].into(),
    };
    assert!(cookie(&broken).iter().all(|&b| b == 255));
}

#[test]
fn the_shader_finds_the_parts_of_a_view() {
    use std::mem::offset_of;
    let source = format!(
        "{}{}\n{}",
        before_shadows(),
        "@group(0) @binding(0) var<uniform> globals: Globals; struct Globals { grid: Grid }
@group(0) @binding(1) var atlas: texture_depth_2d_array;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
@group(0) @binding(3) var<storage, read> shadow_views: array<ShadowView>;
@group(0) @binding(4) var cookies: texture_2d_array<f32>;
@group(0) @binding(5) var cookie_sampler: sampler;",
        wgsl()
    );
    let module = naga::front::wgsl::parse_str(&source)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
    let ty = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("ShadowView"))
        .unwrap()
        .1;
    let naga::TypeInner::Struct { members, span } = &ty.inner else {
        panic!("{ty:?}")
    };
    let found: Vec<_> = members
        .iter()
        .map(|m| (m.name.as_deref().unwrap(), m.offset as usize))
        .collect();
    let expected = [
        ("from_world", offset_of!(ShadowView, from_world)),
        ("rect", offset_of!(ShadowView, rect)),
        ("page", offset_of!(ShadowView, page)),
        ("texel", offset_of!(ShadowView, texel)),
        ("far", offset_of!(ShadowView, far)),
        ("widen", offset_of!(ShadowView, widen)),
    ];
    assert_eq!(found, expected);
    assert_eq!(*span as usize, size_of::<ShadowView>());
}

/// What `shadow.wgsl` needs before it: the BRDF, whose tables it doesn't read, the lamps and the
/// area lights.
fn before_shadows() -> String {
    crate::brdf::wgsl(1, 0)
        + include_str!("../brdf.wgsl")
        + &crate::cluster::wgsl()
        + &crate::area::shader(true)
}

// What follows draws, on a graphics card if there is one. Without, it checks only the calls.

fn gpu() -> (Gpu, bool) {
    match pollster::block_on(Gpu::new()) {
        Ok(gpu) => (gpu, true),
        Err(e) => {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "SKIPPED the shadows of the graphics card: {e}"
            );
            (Gpu::noop(), false)
        }
    }
}

const SIZE: [u32; 2] = [256, 192];

fn thing(shape: Shape, at: Vec3, turn: f32) -> Thing {
    Thing {
        shape,
        at: Transform {
            position: at,
            rotation: Quat::from_axis_angle(Vec3::Y, turn),
        },
        color: [180; 3],
        squares: false,
        glow: 0.0,
        material: Material::dielectric(0.9),
    }
}

/// A floor, two boxes that stand on it, so that a shadow that leaves its caster shows, and a
/// ball above it.
fn stage() -> (Thing, Vec<Thing>) {
    let floor = thing(
        Shape::Box {
            half: Vec3::new(30.0, 0.1, 30.0),
        },
        Vec3::new(0.0, -0.1, 0.0),
        0.0,
    );
    let casters = vec![
        thing(
            Shape::Box {
                half: Vec3::new(0.6, 0.8, 0.5),
            },
            Vec3::new(-2.0, 0.8, -1.0),
            0.5,
        ),
        thing(
            Shape::Box {
                half: Vec3::new(0.4, 1.2, 0.4),
            },
            Vec3::new(2.2, 1.2, 1.5),
            -0.3,
        ),
        thing(Shape::Sphere { radius: 0.6 }, Vec3::new(0.3, 1.4, 2.4), 0.0),
    ];
    (floor, casters)
}

fn draw(
    gpu: &Gpu,
    view: &View,
    lights: &[Light],
    budget: ShadowBudget,
    things: &[Thing],
) -> Vec<[f32; 3]> {
    draw_with_cookies(gpu, view, lights, budget, things, &[])
}

fn draw_with_cookies(
    gpu: &Gpu,
    view: &View,
    lights: &[Light],
    budget: ShadowBudget,
    things: &[Thing],
    cookies: &[Texture],
) -> Vec<[f32; 3]> {
    let canvas = Canvas::new(gpu, SIZE);
    let mut renderer = Renderer::new(gpu, Canvas::FORMAT);
    renderer.set_shadow_budget(gpu, budget);
    renderer.set_cookies(gpu, cookies);
    renderer.set_lights(lights);
    renderer.draw(gpu, &canvas.frame(), view, things);
    let srgb = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    canvas
        .read(gpu)
        .unwrap()
        .chunks(4)
        .map(|p| [srgb(p[0]), srgb(p[1]), srgb(p[2])])
        .collect()
}

/// Where the ray through the middle of pixel `i` meets the floor, if it does before anything
/// else.
#[allow(clippy::cast_precision_loss)] // Small numbers.
fn on_floor(view: &View, i: usize, casters: &[Thing]) -> Option<Vec3> {
    let [w, h] = SIZE.map(|n| n as usize);
    let (x, y) = (i % w, i / w);
    let aspect = SIZE[0] as f32 / SIZE[1] as f32;
    let ray = view.ray(
        aspect,
        (x as f32 + 0.5) / w as f32 * 2.0 - 1.0,
        1.0 - (y as f32 + 0.5) / h as f32 * 2.0,
    );
    if ray.y >= -1e-3 {
        return None;
    }
    let p = view.eye + ray * (-view.eye.y / ray.y);
    if p.x.abs() > 25.0 || p.z.abs() > 25.0 || casters.iter().any(|c| c.blocks(view.eye, p)) {
        return None;
    }
    Some(p)
}

/// How the light reaches a point, as the test sees it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Truth {
    Lit,
    Shadowed,
    /// Within `blur` of the edge of a shadow, where the samples around a point soften it.
    Edge,
}

/// Whether `casters` hide the light from `p` and from the points around it on the floor.
fn truth(p: Vec3, to_light: impl Fn(Vec3) -> Vec3, blur: f32, casters: &[Thing]) -> Truth {
    let hidden = |q: Vec3| casters.iter().any(|c| c.blocks(q, to_light(q)));
    let around = (0..8).map(|k| {
        #[allow(clippy::cast_precision_loss)] // Small numbers.
        let a = k as f32 / 8.0 * std::f32::consts::TAU;
        p + Vec3::new(a.cos(), 0.0, a.sin()) * blur
    });
    let all: Vec<bool> = std::iter::once(p).chain(around).map(hidden).collect();
    if all.iter().all(|&h| h) {
        Truth::Shadowed
    } else if all.iter().all(|&h| !h) {
        Truth::Lit
    } else {
        Truth::Edge
    }
}

/// How the shadows of one light came out on the floor.
#[derive(Debug, Default)]
struct Score {
    lit: usize,
    shadowed: usize,
    /// Lit pixels that came out dark: acne.
    acne: usize,
    /// Shadowed pixels that came out lit: light that leaks, or a shadow that leaves its caster.
    leaks: usize,
}

impl Score {
    #[allow(clippy::cast_precision_loss)] // Small numbers.
    fn shares(&self) -> (f64, f64) {
        (
            self.acne as f64 / self.lit.max(1) as f64,
            self.leaks as f64 / self.shadowed.max(1) as f64,
        )
    }
}

/// Three pictures of one view, in linear light: lit by a light with its shadows, by the same
/// light without them, and without the light.
struct Pictures {
    shadowed: Vec<[f32; 3]>,
    open: Vec<[f32; 3]>,
    none: Vec<[f32; 3]>,
}

/// Scores each pixel of the floor that the light reaches against the truth. `texel` is the size
/// of a texel of the shadow at a point, in metres, from which the blur of an edge follows.
fn tally(
    view: &View,
    pictures: &Pictures,
    to_light: impl Fn(Vec3) -> Vec3,
    texel: impl Fn(Vec3) -> f32,
) -> Score {
    let casters = stage().1;
    let Pictures {
        shadowed,
        open,
        none,
    } = pictures;
    let mut score = Score::default();
    for i in 0..shadowed.len() {
        let Some(p) = on_floor(view, i, &casters) else {
            continue;
        };
        let light = open[i][1] - none[i][1];
        // Where the light gives enough to tell, below white.
        if light < 0.05 || open[i][1] > 0.95 {
            continue;
        }
        let share = (open[i][1] - shadowed[i][1]) / light;
        // The samples around a point reach 1.5 texels, and the point is lifted up to 3.
        match truth(p, &to_light, 4.0 * texel(p), &casters) {
            Truth::Lit => {
                score.lit += 1;
                score.acne += usize::from(share > 0.5);
            }
            Truth::Shadowed => {
                score.shadowed += 1;
                score.leaks += usize::from(share < 0.5);
            }
            Truth::Edge => {}
        }
    }
    score
}

/// The floor and its casters.
fn staged() -> Vec<Thing> {
    let (floor, casters) = stage();
    std::iter::once(floor).chain(casters).collect()
}

/// Draws the floor lit by `with`, then by `without`, then as `dark` has it.
fn pictures(
    gpu: &Gpu,
    view: &View,
    with: &[Light],
    without: &[Light],
    dark: (&View, &[Light]),
) -> Pictures {
    let things = staged();
    let budget = ShadowBudget::default();
    Pictures {
        shadowed: draw(gpu, view, with, budget, &things),
        open: draw(gpu, view, without, budget, &things),
        none: draw(gpu, dark.0, dark.1, budget, &things),
    }
}

fn report(name: &str, score: &Score) {
    use std::io::Write;
    let (acne, leaks) = score.shares();
    let _ = writeln!(
        std::io::stderr(),
        "{name}: {} lit, {} shadowed, acne {:.4}%, leaks {:.4}%",
        score.lit,
        score.shadowed,
        acne * 100.0,
        leaks * 100.0
    );
}

/// The numbers the issue asks for: a known occluder darkens the pixels it should, and acne and
/// shadows that leave their casters stay below a set share.
fn holds(name: &str, score: &Score) {
    report(name, score);
    let (acne, leaks) = score.shares();
    assert!(
        score.lit > 2000 && score.shadowed > 300,
        "{name}: {score:?}"
    );
    assert!(acne < 0.002, "{name}: {score:?}");
    assert!(leaks < 0.01, "{name}: {score:?}");
}

/// The texel of the cascade that holds `p`, as `cascaded` in shadow.wgsl picks it.
fn cascade_texel(plan: &Plan, first: u32, view: &View, p: Vec3) -> f32 {
    let m = view.eye_matrix();
    let depth = -(m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + m[3][2]);
    (0..CASCADES)
        .map(|c| plan.views[first as usize + c])
        .find(|v| depth <= v.far)
        .map_or(0.0, |v| v.texel)
}

#[allow(clippy::cast_precision_loss)] // Small numbers.
fn aspect() -> f32 {
    SIZE[0] as f32 / SIZE[1] as f32
}

/// Where the sun shines from in [`VIEW`], far enough to pass every caster.
fn sun_from(q: Vec3) -> Vec3 {
    q + VIEW.to_sun.normalized().unwrap() * 100.0
}

#[test]
fn the_sun_casts_through_its_cascades() {
    let (gpu, draws) = gpu();
    let below = View {
        to_sun: -Vec3::Y,
        ..VIEW
    };
    let plan = Plan::new(&VIEW, aspect(), &[], ShadowBudget::default());
    let things = staged();
    let pictures = Pictures {
        shadowed: draw(&gpu, &VIEW, &[], ShadowBudget::default(), &things),
        // Without a budget, the sun casts none.
        open: draw(
            &gpu,
            &VIEW,
            &[],
            ShadowBudget { views: 0, pages: 1 },
            &things,
        ),
        none: draw(&gpu, &below, &[], ShadowBudget::default(), &things),
    };
    if draws {
        let texel = |p| cascade_texel(&plan, plan.sun, &VIEW, p);
        holds("sun", &tally(&VIEW, &pictures, sun_from, texel));
    }
}

#[test]
fn a_parallel_light_casts_through_its_cascades() {
    let (gpu, draws) = gpu();
    let view = View {
        to_sun: -Vec3::Y,
        ..VIEW
    };
    let toward = Vec3::new(-0.8, -0.7, 0.4);
    let moon = Light {
        strength: 0.6,
        ..light(Vec3::ZERO, Beam::Parallel { toward })
    };
    let plan = Plan::new(&view, aspect(), &[moon], ShadowBudget::default());
    let first = plan.shadows[0];
    let to_light = -toward.normalized().unwrap();
    let without = Light {
        shadows: false,
        ..moon
    };
    let pictures = pictures(&gpu, &view, &[moon], &[without], (&view, &[]));
    if draws {
        let texel = |p| cascade_texel(&plan, first, &view, p);
        holds(
            "parallel",
            &tally(&view, &pictures, |q| q + to_light * 100.0, texel),
        );
    }
}

/// The texel of view `v` of a perspective light at `p`, in metres.
fn perspective_texel(v: &ShadowView, p: Vec3) -> f32 {
    v.texel * project(&v.from_world, p).1
}

fn lamp_score(gpu: &Gpu, draws: bool, name: &str, lamp: Light) {
    let view = View {
        to_sun: -Vec3::Y,
        ..VIEW
    };
    let plan = Plan::new(&view, aspect(), &[lamp], ShadowBudget::default());
    let first = plan.shadows[0];
    let cube = first & CUBE != 0;
    let first = (first & !CUBE) as usize;
    let without = Light {
        shadows: false,
        ..lamp
    };
    let pictures = pictures(gpu, &view, &[lamp], &[without], (&view, &[]));
    if draws {
        let texel = |p: Vec3| {
            let face = if cube { face_toward(p - lamp.at) } else { 0 };
            perspective_texel(&plan.views[first + face], p)
        };
        holds(name, &tally(&view, &pictures, |_| lamp.at, texel));
    }
}

#[test]
fn a_bulb_casts_through_its_cube() {
    let (gpu, draws) = gpu();
    let bulb = Light {
        strength: 10.0,
        reach: 14.0,
        ..light(Vec3::new(0.4, 3.2, 0.2), Beam::Around)
    };
    lamp_score(&gpu, draws, "bulb", bulb);
}

#[test]
fn a_spot_casts_through_its_view() {
    let (gpu, draws) = gpu();
    let spot = Light {
        strength: 14.0,
        reach: 14.0,
        ..light(
            Vec3::new(-0.5, 4.0, 1.0),
            Beam::Cone {
                toward: Vec3::new(0.1, -1.0, -0.15),
                inner: 0.6,
                outer: 0.9,
            },
        )
    };
    lamp_score(&gpu, draws, "spot", spot);
}

#[test]
fn a_wide_spot_casts_through_a_cube() {
    let (gpu, draws) = gpu();
    let spot = Light {
        strength: 10.0,
        reach: 14.0,
        ..light(
            Vec3::new(0.5, 3.5, 0.0),
            Beam::Cone {
                toward: Vec3::new(0.0, -1.0, 0.1),
                inner: 1.2,
                outer: 1.5,
            },
        )
    };
    lamp_score(&gpu, draws, "wide spot", spot);
}

/// Points over area light `l`, as `n` × `n`, each with its normal there.
fn over_light(l: &Lamp, n: u16) -> Vec<(Vec3, Vec3)> {
    let v3 = |a: [f32; 3]| Vec3::new(a[0], a[1], a[2]);
    let (at, toward, across, up) = (v3(l.at), v3(l.toward), v3(l.across), v3(l.up));
    let mut out = vec![];
    for i in 0..n {
        for j in 0..n {
            let (u, w) = (
                (f32::from(i) + 0.5) / f32::from(n),
                (f32::from(j) + 0.5) / f32::from(n),
            );
            let a = w * std::f32::consts::TAU;
            out.push(match l.shape {
                crate::area::RECTANGLE => {
                    (at + across * (2.0 * u - 1.0) + up * (2.0 * w - 1.0), toward)
                }
                crate::area::DISC => (at + (across * a.cos() + up * a.sin()) * u.sqrt(), toward),
                _ => {
                    let (e1, e2, _) = crate::view::axes(across);
                    let normal = e1 * a.cos() + e2 * a.sin();
                    (at + across * (2.0 * u - 1.0) + normal * l.radius, normal)
                }
            });
        }
    }
    out
}

/// How a soft shadow came out on the floor, against the share of the light that rays from each
/// point see.
#[derive(Debug, Default)]
struct Soft {
    counted: usize,
    error: f64,
    /// Where the light is partly hidden, and how far the picture is from it there.
    penumbra: usize,
    penumbra_error: f64,
    /// Of those, how many came out between light and shadow, not one or the other.
    between: usize,
    lit: usize,
    acne: usize,
    shadowed: usize,
    leaks: usize,
}

/// The share of the light of `points` that reaches `p` on the floor past `casters`, each point
/// weighed by the light it gives there. None if none gives any.
fn seen_share(points: &[(Vec3, Vec3)], p: Vec3, casters: &[Thing]) -> Option<f64> {
    let (mut seen, mut all) = (0.0f64, 0.0f64);
    for &(q, normal) in points {
        let way = q - p;
        let d2 = way.length_squared();
        let to_light = way / d2.sqrt();
        let weight = to_light.y.max(0.0) * (-to_light).dot(normal).max(0.0) / d2;
        all += f64::from(weight);
        if weight > 0.0 && !casters.iter().any(|c| c.blocks(p, q)) {
            seen += f64::from(weight);
        }
    }
    (all > 0.0).then(|| seen / all)
}

/// Scores the floor lit by area light `light` against rays from each pixel's point to many
/// points of the light, weighed by how much light each gives the floor.
fn soft_tally(view: &View, pictures: &Pictures, light: &Light) -> Soft {
    let casters = stage().1;
    let l = Lamp::new(light);
    let points = over_light(&l, 12);
    let mut score = Soft::default();
    for i in 0..pictures.shadowed.len() {
        let Some(p) = on_floor(view, i, &casters) else {
            continue;
        };
        let (open, none) = (pictures.open[i][1], pictures.none[i][1]);
        let given = open - none;
        if given < 0.05 || open > 0.95 {
            continue;
        }
        let Some(truth) = seen_share(&points, p, &casters) else {
            continue;
        };
        let got = f64::from((pictures.shadowed[i][1] - none) / given);
        score.counted += 1;
        score.error += (got - truth).abs();
        if truth > 0.05 && truth < 0.95 {
            score.penumbra += 1;
            score.penumbra_error += (got - truth).abs();
            score.between += usize::from(got > 0.1 && got < 0.9);
        } else if truth >= 0.99 {
            score.lit += 1;
            score.acne += usize::from(got < 0.5);
        } else if truth <= 0.01 {
            score.shadowed += 1;
            score.leaks += usize::from(got > 0.5);
        }
    }
    score
}

fn soft_score(gpu: &Gpu, draws: bool, name: &str, light: Light) -> Option<Soft> {
    let view = View {
        to_sun: -Vec3::Y,
        ..VIEW
    };
    let without = Light {
        shadows: false,
        ..light
    };
    let pictures = pictures(gpu, &view, &[light], &[without], (&view, &[]));
    if !draws {
        return None;
    }
    let score = soft_tally(&view, &pictures, &light);
    #[allow(clippy::cast_precision_loss)] // Small numbers.
    {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "{name}: {} pixels, mean error {:.3}; penumbra {} pixels, mean error {:.3}, {:.1}% \
             between; acne {} of {}, leaks {} of {}",
            score.counted,
            score.error / score.counted.max(1) as f64,
            score.penumbra,
            score.penumbra_error / score.penumbra.max(1) as f64,
            100.0 * score.between as f64 / score.penumbra.max(1) as f64,
            score.acne,
            score.lit,
            score.leaks,
            score.shadowed,
        );
    }
    Some(score)
}

fn area(beam: Beam) -> Light {
    Light {
        strength: 10.0,
        reach: 14.0,
        ..light(Vec3::new(0.4, 3.6, 0.3), beam)
    }
}

/// The numbers of a soft shadow: near the rays in the half shadow, and mostly between light and
/// shadow there, with no acne or leaks.
fn soft_holds(name: &str, score: &Soft, penumbra: f64) {
    #[allow(clippy::cast_precision_loss)] // Small numbers.
    let share = |a: usize, b: usize| a as f64 / b.max(1) as f64;
    #[allow(clippy::cast_precision_loss)] // Small numbers.
    let mean = |sum: f64, n: usize| sum / n.max(1) as f64;
    assert!(
        score.penumbra > 2000 && score.lit > 5000 && score.shadowed > 500,
        "{name}: {score:?}"
    );
    assert!(mean(score.error, score.counted) < 0.05, "{name}: {score:?}");
    assert!(
        mean(score.penumbra_error, score.penumbra) < penumbra,
        "{name}: {score:?}"
    );
    assert!(
        share(score.between, score.penumbra) > 0.6,
        "{name}: {score:?}"
    );
    assert!(share(score.acne, score.lit) < 0.002, "{name}: {score:?}");
    assert!(
        share(score.leaks, score.shadowed) < 0.01,
        "{name}: {score:?}"
    );
}

#[test]
fn area_lights_cast_soft_shadows_as_rays_see_them() {
    let (gpu, draws) = gpu();
    for (name, beam, penumbra) in [
        (
            "rectangle",
            Beam::Rectangle {
                toward: -Vec3::Y,
                across: Vec3::new(1.0, 0.0, 0.3),
                size: [1.6, 1.0],
                visible: false,
            },
            0.12,
        ),
        (
            "disc",
            Beam::Disc {
                toward: Vec3::new(0.1, -1.0, 0.0),
                radius: 0.6,
                visible: false,
            },
            0.12,
        ),
        (
            "tube",
            Beam::Tube {
                along: Vec3::new(1.0, 0.0, 0.2),
                length: 1.6,
                radius: 0.04,
                visible: false,
            },
            0.15,
        ),
    ] {
        if let Some(score) = soft_score(&gpu, draws, name, area(beam)) {
            soft_holds(name, &score, penumbra);
        }
    }
}

/// The measure of soft shadows itself, also on CI: pictures made from the rays score no error,
/// and hard or turned ones are counted.
#[test]
fn the_soft_measure_scores_the_rays_and_counts_what_is_wrong() {
    let view = View {
        to_sun: -Vec3::Y,
        ..VIEW
    };
    let light = area(Beam::Rectangle {
        toward: -Vec3::Y,
        across: Vec3::new(1.0, 0.0, 0.3),
        size: [1.6, 1.0],
        visible: false,
    });
    let casters = stage().1;
    let points = over_light(&Lamp::new(&light), 12);
    let pixels = (SIZE[0] * SIZE[1]) as usize;
    let truth: Vec<Option<f64>> = (0..pixels)
        .map(|i| on_floor(&view, i, &casters).and_then(|p| seen_share(&points, p, &casters)))
        .collect();
    #[allow(clippy::cast_possible_truncation)]
    let made = |light: &dyn Fn(f64) -> f64| Pictures {
        shadowed: truth
            .iter()
            .map(|t| [0.0, t.map_or(0.0, |t| 0.5 * light(t) as f32), 0.0])
            .collect(),
        open: vec![[0.0, 0.5, 0.0]; pixels],
        none: vec![[0.0; 3]; pixels],
    };
    let right = soft_tally(&view, &made(&|t| t), &light);
    assert!(
        right.penumbra > 2000 && right.lit > 5000 && right.shadowed > 500,
        "{right:?}"
    );
    assert!(
        right.error < 1e-3 && right.penumbra_error < 1e-3,
        "{right:?}"
    );
    assert_eq!((right.acne, right.leaks), (0, 0));
    let hard = soft_tally(&view, &made(&|t| t.round()), &light);
    #[allow(clippy::cast_precision_loss)]
    let mean = hard.penumbra_error / hard.penumbra as f64;
    assert!(mean > 0.15 && hard.between == 0, "{hard:?}");
    let turned = soft_tally(&view, &made(&|t| 1.0 - t), &light);
    assert_eq!((turned.acne, turned.leaks), (right.lit, right.shadowed));
}

/// A light ten centimetres across casts a sharp shadow: a twelfth of the half shadow of one
/// that is 1.6 m by 1 m.
#[test]
fn a_small_area_light_casts_a_sharp_shadow() {
    let (gpu, draws) = gpu();
    let small = area(Beam::Rectangle {
        toward: -Vec3::Y,
        across: Vec3::X,
        size: [0.1, 0.1],
        visible: false,
    });
    if let Some(score) = soft_score(&gpu, draws, "small rectangle", small) {
        #[allow(clippy::cast_precision_loss)] // Small numbers.
        let (error, leaks) = (
            score.error / score.counted as f64,
            score.leaks as f64 / score.shadowed as f64,
        );
        assert!(score.penumbra < 600 && error < 0.01, "{score:?}");
        assert!(score.shadowed > 3000 && leaks < 0.01, "{score:?}");
        assert_eq!(score.acne, 0, "{score:?}");
    }
}

/// `lamp_through` of shadow.wgsl on the graphics card, for a bulb at [`SEAM_BULB`] whose atlas
/// is all shadow: inside a face, no light passes. A point that leaves the face it looks up gets
/// the light of a tile that knows nothing: all of it.
#[test]
fn a_cube_leaks_no_light_at_the_edges_of_its_faces() {
    let (gpu, draws) = gpu();
    let device = &gpu.device;
    let cases = seam_cases();
    let main = format!(
        "@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let i = id.x;
    if i >= arrayLength(&results) {{
        return;
    }}
    let at = vec3f({:?}, {:?}, {:?});
    let bulb = Lamp(at, 8.0, vec3f(1.0), 0.0, vec3f(0.0, 1.0, 0.0), 1.0, -1.0, 0.0, CUBE, NO_VIEW, vec3f(0.0), 0u, vec3f(0.0), 0.0);
    let world = cases[2u * i].xyz;
    let normal = cases[2u * i + 1u].xyz;
    results[i] = lamp_through(bulb, world, normal, normalize(at - world)).x;
}}",
        SEAM_BULB.x, SEAM_BULB.y, SEAM_BULB.z
    );
    let source = format!(
        "{}{}\n{}\n{main}",
        before_shadows(),
        "@group(0) @binding(0) var<uniform> globals: Globals; struct Globals { grid: Grid }
@group(0) @binding(1) var atlas: texture_depth_2d_array;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
@group(0) @binding(3) var<storage, read> shadow_views: array<ShadowView>;
@group(0) @binding(4) var cookies: texture_2d_array<f32>;
@group(0) @binding(5) var cookie_sampler: sampler;
@group(0) @binding(6) var<storage, read> cases: array<vec4f>;
@group(0) @binding(7) var<storage, read_write> results: array<f32>;",
        wgsl(),
    );
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("seams"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("seams"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    // Never drawn into, so every texel is at depth 0, in front of every point.
    let atlas = Atlas::new(&gpu, ShadowBudget { views: 6, pages: 1 });
    gpu.queue
        .write_buffer(&atlas.views, 0, bytemuck::cast_slice(&seam_views()));
    let input: Vec<[f32; 4]> = cases
        .iter()
        .flat_map(|(w, n)| [[w.x, w.y, w.z, 0.0], [n.x, n.y, n.z, 0.0]])
        .collect();
    let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("cases"),
        contents: bytemuck::cast_slice(&input),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let size = (cases.len() * 4) as u64;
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
    let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        compare: Some(wgpu::CompareFunction::LessEqual),
        ..Default::default()
    });
    let cookie_sampler = device.create_sampler(&Default::default());
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            (1, wgpu::BindingResource::TextureView(&atlas.pages)),
            (2, wgpu::BindingResource::Sampler(&shadow_sampler)),
            (3, atlas.views.as_entire_binding()),
            (4, wgpu::BindingResource::TextureView(&atlas.cookie_view)),
            (5, wgpu::BindingResource::Sampler(&cookie_sampler)),
            (6, input.as_entire_binding()),
            (7, output.as_entire_binding()),
        ]
        .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource }),
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(u32::try_from(cases.len().div_ceil(64)).unwrap(), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &read, 0, size);
    gpu.queue.submit([encoder.finish()]);
    read.map_async(wgpu::MapMode::Read, .., |_| ());
    gpu.wait().unwrap();
    let bytes = read.get_mapped_range(..).unwrap();
    let light: &[f32] = bytemuck::cast_slice(&bytes);
    if !draws {
        return;
    }
    let leaks: Vec<_> = cases.iter().zip(light).filter(|(_, l)| **l > 0.0).collect();
    assert!(
        leaks.is_empty(),
        "{} of {} leak, as {:?}",
        leaks.len(),
        cases.len(),
        leaks[0]
    );
}

/// A cookie whose top left quarter is white and the rest black darkens the floor under the spot
/// where it should: the top toward the spot's up, the left away from its right.
#[test]
fn a_cookie_shapes_the_light_of_a_spot() {
    let (gpu, draws) = gpu();
    let view = View {
        to_sun: -Vec3::Y,
        ..VIEW
    };
    let toward = Vec3::new(0.0, -1.0, 0.0);
    let outer = 0.7;
    let spot = Light {
        strength: 10.0,
        reach: 10.0,
        // With a tile, whose border the cookie leaves out.
        shadows: true,
        cookie: Some(3),
        ..light(
            Vec3::new(0.0, 4.0, 0.0),
            Beam::Cone {
                toward,
                inner: outer - 0.05,
                outer,
            },
        )
    };
    let mut rgba = vec![0u8; 4 * 4 * 4];
    for (i, p) in rgba.chunks_mut(4).enumerate() {
        let white = i % 4 < 2 && i / 4 < 2;
        p.copy_from_slice(&if white { [255; 4] } else { [0, 0, 0, 255] });
    }
    let picture = Texture {
        size: [4, 4],
        rgba: rgba.into(),
    };
    let floor = stage().0;
    let blank = Texture {
        size: [1, 1],
        rgba: vec![255; 4].into(),
    };
    let mut cookies = vec![blank; 4];
    cookies[3] = picture;
    let budget = ShadowBudget::default();
    let through = draw_with_cookies(&gpu, &view, &[spot], budget, &[floor], &cookies);
    let open = draw(
        &gpu,
        &view,
        &[Light {
            cookie: None,
            ..spot
        }],
        budget,
        &[floor],
    );
    let none = draw(&gpu, &view, &[], budget, &[floor]);
    if !draws {
        return;
    }
    if draws {
        let pictures = Pictures {
            shadowed: through,
            open,
            none,
        };
        let (counted, wrong) = cookie_tally(&view, &spot, &pictures);
        assert!(counted > 1000, "{counted}");
        assert_eq!(wrong, 0, "of {counted}");
    }
}

/// How much of a spot's light the cookie of [`a_cookie_shapes_the_light_of_a_spot`] lets
/// through to `p`: all in its top left quarter, none elsewhere. None near where the picture
/// blends its quarters.
fn cookie_through(spot: &Light, p: Vec3) -> Option<f32> {
    let Beam::Cone { toward, outer, .. } = spot.beam else {
        return None;
    };
    let (right, up, _) = axes(-toward);
    let away = p - spot.at;
    let depth = away.dot(toward);
    let (u, v) = (
        away.dot(right) / (depth * outer.tan()) * 0.5 + 0.5,
        0.5 - away.dot(up) / (depth * outer.tan()) * 0.5,
    );
    if (u - 0.5).abs() < 0.15 || (v - 0.5).abs() < 0.15 {
        return None;
    }
    Some(if u < 0.5 && v < 0.5 { 1.0 } else { 0.0 })
}

/// The pixels of the floor that the spot lights and the cookie decides, and those of them whose
/// light differs from what the cookie lets through by more than 0.2.
fn cookie_tally(view: &View, spot: &Light, pictures: &Pictures) -> (usize, usize) {
    let (mut counted, mut wrong) = (0, 0);
    for i in 0..pictures.shadowed.len() {
        let Some(p) = on_floor(view, i, &[]) else {
            continue;
        };
        let (through, open, none) = (
            pictures.shadowed[i][1],
            pictures.open[i][1],
            pictures.none[i][1],
        );
        let light = open - none;
        if light < 0.05 || open > 0.95 {
            continue;
        }
        let Some(expected) = cookie_through(spot, p) else {
            continue;
        };
        counted += 1;
        wrong += usize::from(((through - none) / light - expected).abs() > 0.2);
    }
    (counted, wrong)
}

/// The measures above, on pictures made from the truth, also without a graphics card: right
/// pictures score nothing wrong, and each wrong one is counted.
#[test]
fn the_measures_count_acne_leaks_and_wrong_cookies() {
    let floor = |value: &dyn Fn(Vec3) -> f32| -> Vec<[f32; 3]> {
        (0..(SIZE[0] * SIZE[1]) as usize)
            .map(|i| [on_floor(&VIEW, i, &stage().1).map_or(0.0, value); 3])
            .collect()
    };
    // As a perfect renderer would light the floor: dim where a caster hides the light.
    let casters = stage().1;
    let lit = |p: Vec3, from: &dyn Fn(Vec3) -> Vec3| {
        if casters.iter().any(|c| c.blocks(p, from(p))) {
            0.1
        } else {
            0.5
        }
    };
    let plan = Plan::new(&VIEW, aspect(), &[], ShadowBudget::default());
    let texel = |p| cascade_texel(&plan, plan.sun, &VIEW, p);
    let right = Pictures {
        shadowed: floor(&|p| lit(p, &sun_from)),
        open: floor(&|_| 0.5),
        none: floor(&|_| 0.1),
    };
    let score = tally(&VIEW, &right, sun_from, texel);
    holds("the truth", &score);
    assert_eq!((score.acne, score.leaks), (0, 0));
    let dark = Pictures {
        shadowed: floor(&|_| 0.1),
        ..right
    };
    let all_dark = tally(&VIEW, &dark, sun_from, texel);
    assert_eq!(all_dark.acne, all_dark.lit);
    let bright = Pictures {
        shadowed: floor(&|_| 0.5),
        ..dark
    };
    let all_bright = tally(&VIEW, &bright, sun_from, texel);
    assert_eq!(
        (all_bright.acne, all_bright.leaks),
        (0, all_bright.shadowed)
    );
    // A bulb, with the texels of its cube.
    let bulb = light(Vec3::new(0.4, 3.2, 0.2), Beam::Around);
    let plan = Plan::new(&VIEW, aspect(), &[bulb], ShadowBudget::default());
    let first = (plan.shadows[0] & !CUBE) as usize;
    let texel = |p: Vec3| perspective_texel(&plan.views[first + face_toward(p - bulb.at)], p);
    let pictures = Pictures {
        shadowed: floor(&|p| lit(p, &|_| bulb.at)),
        ..bright
    };
    let score = tally(&VIEW, &pictures, |_| bulb.at, texel);
    assert!(score.lit > 2000 && score.shadowed > 300, "{score:?}");
    assert_eq!((score.acne, score.leaks), (0, 0));
    // A cookie: the light it lets through, then the opposite.
    let spot = Light {
        at: Vec3::new(0.0, 4.0, 0.0),
        beam: Beam::Cone {
            toward: -Vec3::Y,
            inner: 0.65,
            outer: 0.7,
        },
        ..bulb
    };
    let inside = |p: Vec3| (p - spot.at).normalized().unwrap().dot(-Vec3::Y) > 0.7f32.cos();
    let through = |flip: bool| {
        move |p: Vec3| match cookie_through(&spot, p) {
            Some(t) if inside(p) => 0.1 + 0.4 * if flip { 1.0 - t } else { t },
            _ => 0.1,
        }
    };
    let cone = Pictures {
        shadowed: floor(&through(false)),
        open: floor(&|p| if inside(p) { 0.5 } else { 0.1 }),
        none: floor(&|_| 0.1),
    };
    let (counted, wrong) = cookie_tally(&VIEW, &spot, &cone);
    assert!(counted > 1000 && wrong == 0, "{counted} {wrong}");
    let flipped = Pictures {
        shadowed: floor(&through(true)),
        ..cone
    };
    assert_eq!(cookie_tally(&VIEW, &spot, &flipped), (counted, counted));
}

/// Shadows of every kind at once, more than the budget, and a smaller budget after, also on CI.
#[test]
fn the_calls_to_wgpu_are_valid_with_every_kind_of_shadow() {
    let gpu = Gpu::noop();
    let mut random = Random(8);
    let lights = scattered(200, &mut random);
    let (floor, mut things) = stage();
    things.push(floor);
    let canvas = Canvas::new(&gpu, [32, 16]);
    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
    renderer.set_lights(&lights);
    renderer.set_cookies(
        &gpu,
        &[Texture {
            size: [3, 2],
            rgba: vec![9; 24].into(),
        }],
    );
    renderer.draw(&gpu, &canvas.frame(), &VIEW, &things);
    for budget in [
        ShadowBudget {
            views: 300,
            pages: 9,
        },
        ShadowBudget { views: 3, pages: 1 },
        ShadowBudget::default(),
    ] {
        renderer.set_shadow_budget(&gpu, budget);
        assert_eq!(renderer.shadow_budget(), budget.clamped());
        renderer.draw(&gpu, &canvas.frame(), &VIEW, &things);
    }
}

/// The corners of a box, the ends of the axes of a ball or a capsule: points of the thing's
/// surface.
fn points_of(t: &Thing) -> Vec<Vec3> {
    let local: Vec<Vec3> = match t.shape {
        Shape::Box { half } => (0..8)
            .map(|k| {
                let s = |bit: i32| if k & bit == 0 { -1.0 } else { 1.0 };
                Vec3::new(half.x * s(1), half.y * s(2), half.z * s(4))
            })
            .collect(),
        Shape::Sphere { radius } => [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z]
            .map(|a| a * radius)
            .to_vec(),
        Shape::Capsule { half, radius } => [Vec3::X, -Vec3::X, Vec3::Z, -Vec3::Z]
            .map(|a| a * radius)
            .into_iter()
            .chain([Vec3::Y * (half + radius), -Vec3::Y * (half + radius)])
            .collect(),
    };
    local.into_iter().map(|p| t.at.apply(p)).collect()
}

/// Things of every shape scattered over the view, some far beyond it.
fn scattered_things(count: usize, random: &mut Random) -> Vec<Thing> {
    (0..count)
        .map(|i| {
            let at = Vec3::new(
                random.between(-40.0, 40.0),
                random.between(-2.0, 10.0),
                random.between(-50.0, 30.0),
            );
            let size = random.between(0.1, 1.5);
            let shape = match i % 3 {
                0 => Shape::Box {
                    half: Vec3::new(size, size * 0.5, size * 1.5),
                },
                1 => Shape::Sphere { radius: size },
                _ => Shape::Capsule {
                    half: size,
                    radius: size * 0.4,
                },
            };
            thing(shape, at, random.between(0.0, 6.0))
        })
        .collect()
}

/// What a view of the shadows draws: never a thing that it can't see, always one that it can.
#[test]
fn a_view_of_the_shadows_draws_only_what_may_cast_into_it() {
    let spot = Light {
        reach: 6.0,
        ..light(Vec3::new(0.0, 5.0, 0.0), SPOT)
    };
    let things = [
        // Below the spot, in its cone.
        thing(Shape::Sphere { radius: 0.5 }, Vec3::new(0.0, 1.0, 0.0), 0.0),
        // Beside it, out of the cone.
        thing(Shape::Sphere { radius: 0.5 }, Vec3::new(6.0, 1.0, 0.0), 0.0),
        // Above it, behind the light.
        thing(Shape::Sphere { radius: 0.5 }, Vec3::new(0.0, 7.0, 0.0), 0.0),
        // Beyond its reach.
        thing(
            Shape::Sphere { radius: 0.5 },
            Vec3::new(0.0, -3.0, 0.0),
            0.0,
        ),
        // A long box from beside the cone into it.
        thing(
            Shape::Box {
                half: Vec3::new(5.0, 0.2, 0.2),
            },
            Vec3::new(5.0, 1.0, 0.0),
            0.0,
        ),
    ];
    let view = View {
        to_sun: -Vec3::Y,
        ..VIEW
    };
    let plan = Plan::new(&view, 1.5, &[spot], ShadowBudget::default());
    assert_eq!(plan.drawn_into(&things), [vec![0, 4]]);

    // Many lights of every kind, many things: what the view can see is always drawn.
    let mut random = Random(11);
    let lights = scattered(60, &mut random);
    let things = scattered_things(400, &mut random);
    let plan = Plan::new(&VIEW, 1.5, &lights, ShadowBudget::default());
    let drawn = plan.drawn_into(&things);
    let mut pairs = 0;
    for (slot, list) in drawn.iter().enumerate() {
        let m = &plan.views[plan.drawn[slot].0].from_world;
        for (i, t) in things.iter().enumerate() {
            let inside = points_of(t).into_iter().any(|p| {
                let ([x, y, z], w) = project(m, p);
                w > 0.0 && x.abs() <= 1.0 && y.abs() <= 1.0 && (0.0..=1.0).contains(&z)
            });
            assert!(!inside || list.contains(&i), "view {slot} sees thing {i}");
        }
        pairs += list.len();
    }
    let all = drawn.len() * things.len();
    use std::io::Write;
    let _ = writeln!(
        std::io::stderr(),
        "{} views draw {pairs} of {all} things in all",
        drawn.len()
    );
    assert!(drawn.len() == 40 && pairs * 4 < all, "{pairs} of {all}");
}

/// A frame draws with the code of area lights only while it has one, and that code changes no
/// pixel where no area light reaches.
#[test]
fn only_a_frame_with_area_lights_draws_with_their_code() {
    let (gpu, draws) = gpu();
    let (floor, mut things) = stage();
    things.push(floor);
    let bulb = Light {
        strength: 6.0,
        reach: 12.0,
        ..light(Vec3::new(0.4, 3.6, 0.3), Beam::Around)
    };
    // Far from what the view sees, so that it lights nothing there.
    let far = Light {
        at: Vec3::new(0.0, 3.0, -300.0),
        reach: 2.0,
        shadows: false,
        ..area(Beam::Disc {
            toward: -Vec3::Y,
            radius: 0.5,
            visible: false,
        })
    };
    let canvas = Canvas::new(&gpu, SIZE);
    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
    let mut picture = |lights: &[Light]| {
        renderer.set_lights(lights);
        renderer.draw(&gpu, &canvas.frame(), &VIEW, &things);
        (renderer.has_areas, canvas.read(&gpu).unwrap())
    };
    let (areas, plain) = picture(&[bulb]);
    assert!(!areas);
    let (areas, with) = picture(&[bulb, far]);
    assert!(areas);
    let (areas, again) = picture(&[bulb]);
    assert!(!areas);
    if draws {
        assert!(plain == again);
        let most = plain
            .iter()
            .zip(&with)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        assert!(most <= 1, "{most}");
        assert!(plain.iter().any(|&b| b > 40), "the bulb lights the stage");
    }
}

/// Culling the things of each view of the shadows changes no pixel, with lights of every kind,
/// figures among the things, and things outside every view.
#[test]
fn culling_the_casters_changes_no_pixel() {
    let (gpu, draws) = gpu();
    let mut random = Random(12);
    let mut lights: Vec<Light> = scattered(40, &mut random)
        .into_iter()
        .map(|l| Light {
            at: Vec3::new(l.at.x * 0.2, 2.0 + l.at.y * 0.3, l.at.z * 0.2),
            ..l
        })
        .collect();
    lights.push(area(Beam::Rectangle {
        toward: -Vec3::Y,
        across: Vec3::X,
        size: [1.0, 0.6],
        visible: false,
    }));
    let mut things = staged();
    things.extend(scattered_things(150, &mut random));
    let figure = crate::Figure {
        at: Transform {
            position: Vec3::new(-1.0, 0.8, 2.0),
            rotation: Quat::from_axis_angle(Vec3::Y, 0.4),
        },
        scale: 0.8,
        positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y].into(),
        normals: vec![Vec3::Z; 3].into(),
        indices: vec![0, 1, 2].into(),
        color: [200; 3],
        material: Material::PLAIN,
        ..crate::Figure::default()
    };
    let far_figure = crate::Figure {
        at: Transform {
            position: Vec3::new(400.0, 0.0, 0.0),
            rotation: Quat::IDENTITY,
        },
        ..figure.clone()
    };
    let picture = |culled: bool| {
        let canvas = Canvas::new(&gpu, SIZE);
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        renderer.casters_culled = culled;
        renderer.set_lights(&lights);
        renderer.draw_with_figures(
            &gpu,
            &canvas.frame(),
            &VIEW,
            &things,
            &[],
            &[figure.clone(), far_figure.clone()],
        );
        canvas.read(&gpu).unwrap()
    };
    let (culled, all) = (picture(true), picture(false));
    if draws {
        assert!(culled == all, "culling the casters changed the picture");
        // And the shadows show.
        let open = {
            let canvas = Canvas::new(&gpu, SIZE);
            let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
            let open: Vec<Light> = lights
                .iter()
                .map(|l| Light {
                    shadows: false,
                    ..*l
                })
                .collect();
            renderer.set_lights(&open);
            renderer.draw(&gpu, &canvas.frame(), &VIEW, &things);
            canvas.read(&gpu).unwrap()
        };
        assert!(open != all);
    }
}
