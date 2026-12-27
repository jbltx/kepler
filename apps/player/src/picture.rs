//! Plays without a window, for agents and measurements.

use crate::{Result, orbit::Orbit, player::Player};
use kepler_render::{Canvas, Gpu, Renderer};
use std::{
    fs::File,
    io::BufWriter,
    path::Path,
    time::{Duration, Instant},
};

const SIZE: [u32; 2] = [1920, 1080];

/// Draws one frame per tick, as fast as it can.
pub fn play(bodies: u16, frames: u64, screenshot: Option<&Path>) -> Result {
    let gpu = pollster::block_on(Gpu::new())?;
    let canvas = Canvas::new(&gpu, SIZE);
    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
    let view = Orbit::new(bodies).view();
    let mut player = Player::new(bodies);
    let (mut ticks, mut draws) = (vec![], vec![]);
    for _ in 0..frames {
        let start = Instant::now();
        player.step()?;
        ticks.push(start.elapsed());
        let start = Instant::now();
        renderer.draw(&gpu, &canvas.frame(), &view, &player.things());
        gpu.wait()?;
        draws.push(start.elapsed());
    }
    println!("tick {}, state {:016x}", player.ticks(), player.hash()?);
    let [width, height] = SIZE;
    println!("{}, {width} x {height}", gpu.name());
    println!("tick   {}", summary(ticks));
    println!("frame  {}", summary(draws));
    if let Some(path) = screenshot {
        save(path, &canvas.read(&gpu)?)
            .map_err(|e| format!("can't write {}: {e}", path.display()))?;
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
