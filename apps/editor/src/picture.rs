//! Draws the editor without a window, for agents and measurements.

use crate::{Failure, Options, draw::Drawing, editor::Editor, show::Show};
use kepler_render::{Canvas, Gpu};
use std::{
    fs::File,
    io::BufWriter,
    path::Path,
    time::{Duration, Instant},
};

const SIZE: [u32; 2] = [1920, 1200];
const SCALE: f32 = 1.5;
const JUMPS: u64 = 200;

/// Plays one tick per frame. Then it draws the picture, and measures jumps through the whole run.
pub fn draw<G: Show>(mut editor: Editor<G>, frames: u64, options: &Options) -> Result<(), Failure> {
    let (first, last) = (editor.run().first(), editor.run().last());
    if frames > last - first {
        return Err(format!("--frames: the run has only {} ticks", last - first).into());
    }
    let gpu = pollster::block_on(Gpu::new())?;
    let canvas = Canvas::new(&gpu, SIZE);
    let theme = options.theme;
    let mut drawing = Drawing::new(&gpu, Canvas::FORMAT, egui::Context::default(), theme);
    let (mut ticks, mut draws) = (vec![], vec![]);
    let mut frame = |editor: &mut Editor<G>| {
        let start = Instant::now();
        drawing.draw(&gpu, &canvas.frame(), input(SIZE, SCALE), editor);
        gpu.wait().map(|()| start.elapsed())
    };
    for _ in 0..frames {
        let start = Instant::now();
        editor.step(1);
        ticks.push(start.elapsed());
        check(&editor)?;
        draws.push(frame(&mut editor)?);
    }
    if let Some(n) = options.select {
        let things = editor.run().game().things();
        let (entity, _) = things
            .get(n)
            .ok_or_else(|| format!("--select: the list has {} entities now", things.len()))?;
        editor.select(Some(*entity));
        // The list needs a second frame to scroll.
        for _ in 0..2 {
            frame(&mut editor)?;
        }
    }
    let run = editor.run();
    println!("tick {}, state {:016x}", run.tick(), run.hash());
    println!("{}, {} x {}", gpu.name(), SIZE[0], SIZE[1]);
    println!("tick   {}", summary(ticks));
    println!("frame  {}", summary(draws));
    if let Some(path) = &options.screenshot {
        save(path, &canvas.read(&gpu)?)
            .map_err(|e| format!("can't write {}: {e}", path.display()))?;
    }

    let mut jumps = vec![];
    for i in 0..JUMPS {
        let to = first + i * 7919 % (last - first + 1);
        let start = Instant::now();
        editor.go_to(to);
        jumps.push(start.elapsed());
        check(&editor)?;
    }
    println!("jump   {}", summary(jumps));
    let snapshots = editor.run().snapshots();
    let megabytes = snapshots.bytes() as f64 / 1e6;
    println!("{} snapshots, {megabytes:.1} MB", snapshots.count());
    Ok(())
}

/// Input for a frame without a window.
pub fn input(size: [u32; 2], scale: f32) -> egui::RawInput {
    #[allow(clippy::cast_precision_loss)] // Never 2^24 pixels.
    let [width, height] = size.map(|pixels| pixels as f32 / scale);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
    let mut input = egui::RawInput {
        screen_rect: Some(screen),
        ..Default::default()
    };
    let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
    viewport.native_pixels_per_point = Some(scale);
    input
}

/// Whether the editor is where the run was.
fn check<G: Show>(editor: &Editor<G>) -> Result<(), Failure> {
    if let Some(trouble) = editor.trouble() {
        return Err(trouble.into());
    }
    let run = editor.run();
    if run.recorded() != Some(run.hash()) {
        return Err(format!("tick {} isn't as recorded", run.tick()).into());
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

fn save(path: &Path, pixels: &[u8]) -> Result<(), Failure> {
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(path)?), SIZE[0], SIZE[1]);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(pixels)?;
    writer.finish()?;
    Ok(())
}
