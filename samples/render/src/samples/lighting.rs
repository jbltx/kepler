//! A square at night under 256 lamps that bob over the ground, spots from above, the moon as a
//! parallel light, and area lights: a lit panel, a disc and a tube. Each pixel reads only the lamps
//! of its cluster, so the bench shows what 256 lamps cost a frame. Each kind of light casts
//! shadows: cascades for the moon, one view for each spot, a cube for each area light, whose
//! shadows are soft, and for each of the nearest lamps, as the budget allows. The spots and the
//! lamps have a switch for their shadows.
//! The spots shine through a window.

use super::view;
use crate::shapes::{block, thing};
use crate::{Dial, Sample, Scene, State, Toggle, look};
use kepler_math::Vec3;
use kepler_render::{Beam, Light, Material, Shape, Texture, Thing, temperature};

/// Lamps on a side of the grid: 256 in all.
pub const SIDE: usize = 16;
/// Spots from above, along the edges of the square.
pub const SPOTS: usize = 12;
/// Area lights: a panel, a disc and a tube.
pub const AREAS: usize = 3;
/// Between two lamps of the grid, in metres.
const SPACING: f32 = 1.0;
/// The colours of the lamps, from a candle to a blue sky, then three that no black body has.
const KELVIN: [f32; 5] = [1900.0, 2700.0, 4000.0, 6500.0, 12_000.0];
const HUES: [[u8; 3]; 3] = [[255, 70, 60], [70, 255, 130], [90, 120, 255]];

/// Where lamp `i` of the grid is at `time`, when it moves.
#[allow(clippy::cast_precision_loss)] // Small numbers.
#[must_use]
pub fn lamp_at(i: usize, time: f32) -> Vec3 {
    let (row, column) = (i / SIDE, i % SIDE);
    let half = (SIDE - 1) as f32 * 0.5;
    let phase = i as f32 * 0.37;
    Vec3::new(
        (column as f32 - half) * SPACING,
        0.45 + 0.2 * (time * 1.3 + phase).sin(),
        (row as f32 - half) * SPACING - 4.0,
    )
}

/// The lamps of the grid, which cast shadows with `shadows`.
#[must_use]
pub fn lamps(time: f32, shadows: bool) -> Vec<Light> {
    (0..SIDE * SIDE)
        .map(|i| Light {
            at: lamp_at(i, time),
            color: if i % 4 == 3 {
                HUES[(i / 4) % HUES.len()]
            } else {
                temperature(KELVIN[i % KELVIN.len()])
            },
            strength: 0.4,
            reach: 1.6,
            beam: Beam::Around,
            shadows,
            cookie: None,
        })
        .collect()
}

/// Spots high above the edges of the square, that point at its middle, with shadows and through
/// a window as asked.
#[allow(clippy::cast_precision_loss)] // Small numbers.
fn spots(shadows: bool, window: bool) -> Vec<Light> {
    (0..SPOTS)
        .map(|i| {
            let angle = i as f32 / SPOTS as f32 * std::f32::consts::TAU;
            let at = Vec3::new(9.0 * angle.cos(), 5.0, -4.0 + 9.0 * angle.sin());
            Light {
                at,
                color: temperature(4500.0),
                strength: 12.0,
                reach: 12.0,
                beam: Beam::Cone {
                    toward: Vec3::new(0.0, -1.0, -4.0) - at * 0.5,
                    inner: 0.15,
                    outer: 0.3,
                },
                shadows,
                cookie: window.then_some(0),
            }
        })
        .collect()
}

/// A window of four panes in a dark wall, for the cookie of the spots.
#[must_use]
pub fn window() -> Texture {
    const SIDE: u32 = 64;
    let rgba = (0..SIDE * SIDE)
        .flat_map(|i| {
            let (x, y) = (i % SIDE, i / SIDE);
            let frame = |a: u32| !(6..58).contains(&a) || (29..35).contains(&a);
            if frame(x) || frame(y) {
                [0, 0, 0, 255]
            } else {
                [255, 250, 235, 255]
            }
        })
        .collect();
    Texture {
        size: [SIDE; 2],
        rgba,
    }
}

/// A lit panel at the back of the square, a disc above its left and a tube on its right, with
/// soft shadows as asked. Each shows its own shape, as bright as its shine.
#[must_use]
pub fn area_lights(shadows: bool) -> [Light; AREAS] {
    let light = |at, color, beam| Light {
        at,
        color,
        strength: 6.0,
        reach: 9.0,
        beam,
        shadows,
        cookie: None,
    };
    [
        light(
            Vec3::new(0.0, 1.6, -13.5),
            temperature(3500.0),
            Beam::Rectangle {
                toward: Vec3::new(0.0, -0.3, 1.0),
                across: Vec3::X,
                size: [4.0, 1.2],
                visible: true,
            },
        ),
        light(
            Vec3::new(-5.0, 3.2, -2.0),
            temperature(2700.0),
            Beam::Disc {
                toward: -Vec3::Y,
                radius: 0.5,
                visible: true,
            },
        ),
        light(
            Vec3::new(5.0, 2.4, -6.0),
            temperature(5500.0),
            Beam::Tube {
                along: Vec3::new(1.0, 0.0, 0.3),
                length: 2.5,
                radius: 0.04,
                visible: true,
            },
        ),
    ]
}

/// The moon: a faint cool light from far away.
fn moon(shadows: bool) -> Light {
    Light {
        at: Vec3::ZERO,
        color: temperature(9000.0),
        strength: 0.15,
        reach: 0.0,
        beam: Beam::Parallel {
            toward: Vec3::new(0.4, -1.0, -0.6),
        },
        shadows,
        cookie: None,
    }
}

#[allow(clippy::cast_precision_loss)] // Small numbers.
fn scene(state: &State, time: f32) -> Scene {
    let mut floor = block(
        Vec3::new(-10.0, -0.2, -15.0),
        Vec3::new(10.0, 0.0, 7.0),
        [150, 150, 156],
    );
    floor.squares = true;
    floor.material = Material::dielectric(0.45);
    let mut things: Vec<Thing> = vec![floor];
    // Pillars between the lamps, and balls from rough to smooth metal.
    for i in 0..20 {
        let (x, z) = ((i % 5) as f32 * 3.0 - 6.0, (i / 5) as f32 * 3.0 - 9.5);
        if i % 2 == 0 {
            things.push(block(
                Vec3::new(x - 0.25, 0.0, z - 0.25),
                Vec3::new(x + 0.25, 1.6, z + 0.25),
                [205, 200, 190],
            ));
        } else {
            let mut ball = thing(
                Shape::Sphere { radius: 0.4 },
                Vec3::new(x, 0.4, z),
                [230, 230, 235],
            );
            ball.material = Material::metal((i % 7) as f32 / 6.0);
            things.push(ball);
        }
    }
    let mut lights = vec![];
    if state.is_on("moon") {
        lights.push(moon(true));
    }
    if state.is_on("lamps") {
        lights.extend(lamps(time, state.is_on("lamp_shadows")));
    }
    if state.is_on("spots") {
        lights.extend(spots(state.is_on("spot_shadows"), state.is_on("window")));
    }
    if state.is_on("areas") {
        lights.extend(area_lights(true));
    }
    Scene {
        // The sun is below the ground: only the sky and the lights.
        views: vec![view(
            Vec3::new(0.0, 7.0, 10.0),
            Vec3::new(0.0, 0.0, -4.5),
            Vec3::new(0.3, -1.0, 0.2),
        )],
        things,
        lights,
        cookies: vec![window()],
        ..Scene::default()
    }
}

const KEY_TIME: f32 = 2.0;

pub fn sample() -> Sample {
    Sample {
        name: "lighting",
        title: "Many lights",
        about: "256 lamps of every colour temperature, spots, the moon and area lights, each with its shadows. Each pixel reads only the lamps of its cluster.",
        toggles: vec![
            Toggle::scene("lamps", "256 lamps", true),
            Toggle::scene("spots", "Spots from above", true),
            Toggle::scene("moon", "The moon, a parallel light, with cascades", true),
            Toggle::scene("areas", "Area lights with soft shadows", true),
            Toggle::scene("spot_shadows", "Shadows of the spots", true),
            Toggle::scene("lamp_shadows", "Shadows of the nearest lamps: cubes", true),
            Toggle::scene("window", "The spots shine through a window", true),
            Toggle::stage("exposure", "Exposure", true),
            Toggle::stage("tone_map", "Tone mapping (ACES)", true),
        ],
        dials: vec![Dial {
            stage: "exposure",
            parameter: "stops",
            label: "Exposure, stops",
            start: 0.0,
            step: 0.5,
            least: -6.0,
            most: 4.0,
        }],
        compare: "tone_map",
        notes: vec![
            "Clustered forward: 16 x 9 tiles and 24 slices, at most 128 lamps a cluster.",
            "Shadows share an atlas of two pages, and at most 40 views a frame.",
            "Area lights shine with linearly transformed cosines, and soften their shadows with their size.",
            "Each area light shows its own shape, as bright as its shine on a mirror.",
            "A view of the shadows draws only what may cast into it.",
        ],
        stages: look::stages(),
        scene,
        key_time: KEY_TIME,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_render::ShadowBudget;
    use kepler_render::cluster::{CLUSTER_LIGHTS, Clusters};
    use kepler_render::shadow::Plan;

    /// No cluster is over its budget, so no lamp is left out, and a pixel reads a few lamps.
    #[test]
    fn every_cluster_holds_all_the_lamps_that_reach_it() {
        let sample = sample();
        let state = State::new(&sample);
        for time in [0.0, KEY_TIME, 7.3] {
            let scene = (sample.scene)(&state, time);
            assert_eq!(scene.lights.len(), 1 + SIDE * SIDE + SPOTS + AREAS);
            let clusters = Clusters::new(&scene.views[0], 16.0 / 9.0, &scene.lights);
            assert!(
                clusters.most() <= CLUSTER_LIGHTS as usize,
                "{}",
                clusters.most()
            );
            assert!(clusters.mean() < 24.0, "{}", clusters.mean());
        }
    }

    /// The default budget gives the moon, every spot and every area light their shadows, and the
    /// lamps nearest to the eye what is left.
    #[test]
    fn every_kind_of_light_casts_shadows_within_the_budget() {
        let sample = sample();
        let state = State::new(&sample);
        let scene = (sample.scene)(&state, KEY_TIME);
        let budget = ShadowBudget::default();
        let plan = Plan::new(&scene.views[0], 16.0 / 9.0, &scene.lights, budget);
        let casting = plan.casting();
        // The sun is below the ground.
        assert!(!plan.sun_casts());
        assert_eq!(casting[0], 0, "the moon first");
        let spots = 1 + SIDE * SIDE..1 + SIDE * SIDE + SPOTS;
        assert!(spots.clone().all(|i| casting.contains(&i)), "{casting:?}");
        let areas = spots.end..spots.end + AREAS;
        assert!(areas.clone().all(|i| casting.contains(&i)), "{casting:?}");
        let lamps = casting
            .iter()
            .filter(|&&i| (1..=SIDE * SIDE).contains(&i))
            .count();
        assert!(lamps > 0, "{casting:?}");
        assert_eq!(4 + SPOTS + 6 * (AREAS + lamps), budget.views, "{casting:?}");
        assert_eq!(plan.tiles().len(), budget.views);
        // Without the switches of shadows, and without the moon and the area lights, which
        // always cast, none.
        let mut state = State::new(&sample);
        for id in ["moon", "spot_shadows", "areas", "lamp_shadows"] {
            state.on.insert(id, false);
        }
        let scene = (sample.scene)(&state, KEY_TIME);
        let plan = Plan::new(&scene.views[0], 16.0 / 9.0, &scene.lights, budget);
        assert!(plan.casting().is_empty());
        assert!(window().rgba.chunks(4).any(|p| p[0] == 0));
    }

    /// Each area light shows its shape, as the panel would in a room.
    #[test]
    fn the_area_lights_show_their_shape() {
        assert!(area_lights(true).iter().all(|l| l.beam.shows()));
    }

    #[test]
    fn the_lamps_stay_above_the_ground_and_differ_in_colour() {
        for time in [0.0, 3.0] {
            assert!((0..SIDE * SIDE).all(|i| lamp_at(i, time).y > 0.2));
        }
        let colors: std::collections::BTreeSet<[u8; 3]> =
            lamps(0.0, false).iter().map(|l| l.color).collect();
        assert_eq!(colors.len(), KELVIN.len() + HUES.len());
    }
}
