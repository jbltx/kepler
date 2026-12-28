//! Plays without a window, for agents and measurements.

use crate::{
    Result, file,
    hud::Hud,
    player::Player,
    script::Press,
    show::{Controls, Show},
    window,
};
use kepler_render::{Canvas, Gpu, Renderer};
use kepler_ui::Screen;
use std::{
    fs::File,
    io::BufWriter,
    path::Path,
    time::{Duration, Instant},
};

const SIZE: [u32; 2] = [1920, 1080];
/// As a window of 1280 points across.
const SCALE: f32 = 1.5;

/// Draws one frame per tick, as fast as it can. `presses` are in the order of their ticks.
pub fn play<S: Show>(
    show: S,
    mut controls: impl Controls<S::Game>,
    presses: &[Press],
    frames: u64,
    screenshot: Option<&Path>,
    replay: Option<&Path>,
    screens: Vec<Screen>,
) -> Result {
    let gpu = pollster::block_on(Gpu::new())?;
    let canvas = Canvas::new(&gpu, SIZE);
    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
    let mut hud = Hud::new(&gpu, Canvas::FORMAT, screens);
    let mut player = Player::new(show);
    window::arrive(&player, &mut controls);
    let mut presses = presses.iter().peekable();
    let (mut ticks, mut draws) = (vec![], vec![]);
    for _ in 0..frames {
        while let Some(press) = presses.next_if(|press| press.tick == player.ticks()) {
            player.input(controls.key(&press.key, press.down));
        }
        let start = Instant::now();
        player.step()?;
        ticks.push(start.elapsed());
        let start = Instant::now();
        let picture = player.picture();
        if let Some(focus) = picture.focus {
            controls.follow(focus, Duration::from_secs(1) / 60);
        }
        let (things, signs) = (&picture.things, &picture.signs);
        let frame = canvas.frame();
        renderer.draw_with_signs(&gpu, &frame, &controls.view(), things, signs);
        hud.draw(&gpu, &frame, &player.values(), SCALE);
        gpu.wait()?;
        draws.push(start.elapsed());
    }
    println!("{}", player.status());
    println!("tick {}, state {:016x}", player.ticks(), player.hash()?);
    let [width, height] = SIZE;
    println!("{}, {width} x {height}", gpu.name());
    println!("tick   {}", summary(ticks));
    println!("frame  {}", summary(draws));
    if let Some(path) = screenshot {
        save(path, &canvas.read(&gpu)?)
            .map_err(|e| format!("can't write {}: {e}", path.display()))?;
    }
    if let Some(path) = replay {
        file::save(path, &player.replay()?)?;
    }
    Ok(())
}

/// `times` has at least one.
fn summary(mut times: Vec<Duration>) -> String {
    times.sort();
    let ms = |i: usize| times[i].as_secs_f64() * 1000.0;
    let last = times.len() - 1;
    format!("{:.2} ms median, {:.2} ms worst", ms(last / 2), ms(last))
}

fn save(path: &Path, pixels: &[u8]) -> Result {
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(path)?), SIZE[0], SIZE[1]);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(pixels)?;
    writer.finish()?;
    Ok(())
}
