//! The effect on the graphics card. A device that draws nothing checks each call, also on CI; a
//! real card must agree with the CPU's run. A machine without one skips those, and says so.

use kepler_math::Vec3;
use kepler_render::{Canvas, Gpu, View};
use kepler_vfx::{Effect, Particles, Run, STEP};
use std::io::Write;

const SPARKS: &str = r##"
name = "sparks"
seed = 9
capacity = 300

[spawn]
rate = 400
duration = 0.5
bursts = [{ at = 0.0, count = 100 }]

[init]
position = { shape = "sphere", radius = 0.1 }
velocity = { shape = "cone", angle = 30, speed = "random(2, 3)" }
life = "random(0.4, 0.6)"
size = 0.2
color = "#ffa040"

[[update]]
modifier = "gravity"

[[update]]
modifier = "drag"
amount = "0.5 * ratio"

[[update]]
modifier = "floor"
bounce = 0.5

[render]
size = "size * curve(ratio, 1, 0.5)"
color = [[0.0, "#ffffff"], [1.0, "#ffffff00"]]
"##;

fn effects() -> [Effect; 2] {
    let additive = Effect::parse(SPARKS).unwrap();
    let alpha = Effect::parse(&SPARKS.replace("[render]", "[render]\nblend = \"alpha\"")).unwrap();
    [additive, alpha]
}

const VIEW: View = View {
    eye: Vec3::new(0.0, 0.8, 4.0),
    target: Vec3::new(0.0, 0.5, 0.0),
    angle: 0.9,
    to_sun: Vec3::Y,
    shadows: 10.0,
    sight: 100.0,
};

#[test]
fn every_call_is_valid() {
    let gpu = Gpu::noop();
    let canvas = Canvas::new(&gpu, [64, 48]);
    for effect in effects() {
        let mut particles = Particles::new(&gpu, &effect, Canvas::FORMAT);
        assert_eq!(particles.effect(), &effect);
        // More steps than one submission holds.
        particles.run_to(&gpu, 0.5);
        assert_eq!(particles.time(), 30.0 * STEP);
        particles.draw(&gpu, &canvas.frame(), &VIEW);
        particles.run_to(&gpu, 0.1);
        assert_eq!(particles.time(), 6.0 * STEP, "earlier starts again");
        particles.run_to(&gpu, -1.0);
        assert_eq!(particles.time(), 0.0);
    }
}

fn gpu() -> Option<Gpu> {
    match pollster::block_on(Gpu::new()) {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "SKIPPED a test that draws: {e}");
            None
        }
    }
}

/// The card runs the same particles as the CPU: the same count, about the same places. Their
/// order in the buffer can differ, as many die and start at once.
#[test]
fn the_card_agrees_with_the_cpu() {
    let Some(gpu) = gpu() else { return };
    let [effect, _] = effects();
    let mut particles = Particles::new(&gpu, &effect, Canvas::FORMAT);
    for time in [0.3, 0.7] {
        particles.run_to(&gpu, time);
        let (on_card, dropped) = particles.read(&gpu).unwrap();
        let mut run = Run::new(&effect);
        while run.time() < particles.time() - STEP / 2.0 {
            run.step().unwrap();
        }
        let card: Vec<_> = on_card.iter().filter(|p| p.alive != 0).collect();
        let cpu: Vec<_> = run.alive().collect();
        let diff = card.len().abs_diff(cpu.len());
        assert!(
            diff * 50 <= cpu.len().max(50),
            "{} and {}",
            card.len(),
            cpu.len()
        );
        assert_eq!(dropped, run.dropped(), "at {time} s");
        let mean = |ps: &[&kepler_vfx::Particle]| {
            ps.iter().fold(Vec3::ZERO, |a, p| a + p.position()) / ps.len().max(1) as f32
        };
        let off = (mean(&card) - mean(&cpu)).length();
        assert!(off < 0.05, "{off} m at {time} s");
    }
}

/// Particles add light to an empty picture, also when they are sorted.
#[test]
fn the_billboards_draw_where_the_particles_are() {
    let Some(gpu) = gpu() else { return };
    for effect in effects() {
        let canvas = Canvas::new(&gpu, [96, 64]);
        let mut particles = Particles::new(&gpu, &effect, Canvas::FORMAT);
        particles.run_to(&gpu, 0.2);
        particles.draw(&gpu, &canvas.frame(), &VIEW);
        let rgba = canvas.read(&gpu).unwrap();
        let lit = rgba.chunks(4).filter(|p| p[0] > 40).count();
        assert!(lit > 20, "{lit} pixels with {:?}", effect.render.blend);
        // Warm: more red than blue.
        let [r, b] = [0, 2].map(|c| rgba.chunks(4).map(|p| u32::from(p[c])).sum::<u32>());
        assert!(r > b, "{r} {b}");
    }
}
