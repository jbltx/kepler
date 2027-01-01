//! Plays without a window, for agents and measurements.

use crate::{
    Result, file,
    hud::{self, Hud},
    look::Look,
    player::Player,
    script::Press,
    settings::{PLATFORM, Settings},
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

/// Where a run without a window writes what it made.
#[derive(Clone, Copy)]
pub struct Out<'a> {
    /// How the game looks: its post effects and presets.
    pub look: &'a Look,
    pub screenshot: Option<&'a Path>,
    pub replay: Option<&'a Path>,
    /// Whether the frames have post effects.
    pub post: bool,
    /// A preset of the game to draw with, and its settings menu open.
    pub preset: Option<&'a str>,
}

/// Draws one frame per tick, as fast as it can. `presses` are in the order of their ticks.
pub fn play<S: Show>(
    gpu: &Gpu,
    show: S,
    mut controls: impl Controls<S::Game>,
    presses: &[Press],
    frames: u64,
    out: Out<'_>,
    screens: Vec<Screen>,
) -> Result {
    let canvas = Canvas::new(gpu, SIZE);
    let mut renderer = Renderer::new(gpu, Canvas::FORMAT);
    let mut settings = match out.preset {
        Some(name) => {
            let mut settings = Settings::new(out.look.clone(), PLATFORM)?.with_menu(&screens);
            settings.pick(name)?;
            settings.open = true;
            settings.apply(&mut renderer, gpu, out.post);
            Some(settings)
        }
        None => {
            out.look.set(&mut renderer, gpu, out.post);
            None
        }
    };
    let mut hud = Hud::new(gpu, Canvas::FORMAT, screens);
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
            controls.turn(picture.turned);
        }
        controls.drive(Duration::from_secs(1) / 60);
        let (things, signs) = (&picture.things, &picture.signs);
        let frame = canvas.frame();
        renderer.draw_with_figures(
            gpu,
            &frame,
            &controls.view(),
            things,
            signs,
            &picture.figures,
        );
        let world = hud::World {
            tags: &picture.tags,
            view: &controls.view(),
            occluders: things,
        };
        let mut values = player.values();
        if let Some(settings) = &mut settings {
            settings.show(&mut values);
        }
        hud.draw(gpu, &frame, &world, &values, SCALE);
        gpu.wait()?;
        draws.push(start.elapsed());
    }
    println!("{}", player.status());
    println!("tick {}, state {:016x}", player.ticks(), player.hash()?);
    let [width, height] = SIZE;
    println!("{}, {width} x {height}", gpu.name());
    println!("tick   {}", summary(ticks));
    println!("frame  {}", summary(draws));
    if let Some(path) = out.screenshot {
        save(path, &canvas.read(gpu)?)
            .map_err(|e| format!("can't write {}: {e}", path.display()))?;
    }
    if let Some(path) = out.replay {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{arena::ArenaShow, follow::Follow, hud};
    use kepler_arena::{DOCUMENTS, SCREENS, Setup};
    use std::sync::Arc;

    /// On a device that draws nothing, so that it also runs on CI. wgpu still checks each call.
    #[test]
    fn arena_and_its_screens_are_drawn_and_saved() {
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let folder = std::env::temp_dir().join(format!("kepler-picture-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (screenshot, replay) = (folder.join("a.png"), folder.join("a.replay"));
        let presses = [Press {
            tick: 1,
            key: "Mouse.LeftButton".into(),
            down: true,
        }];
        // As the window has it, and with a preset and its menu.
        let look = crate::arena::look();
        for preset in [None, Some("low")] {
            let out = Out {
                look: &look,
                screenshot: Some(&screenshot),
                replay: Some(&replay),
                post: true,
                preset,
            };
            let screens = hud::read(&SCREENS, "ui/").unwrap();
            let (show, follow) = (ArenaShow::new(setup.clone()), Follow::new(&setup));
            play(&Gpu::noop(), show, follow, &presses, 3, out, screens).unwrap();
            assert!(std::fs::metadata(&screenshot).unwrap().len() > 0);
            assert!(std::fs::metadata(&replay).unwrap().len() > 0);
        }
        let wrong = Out {
            look: &look,
            screenshot: None,
            replay: None,
            post: false,
            preset: Some("ultra"),
        };
        let (show, follow) = (ArenaShow::new(setup.clone()), Follow::new(&setup));
        let why = play(&Gpu::noop(), show, follow, &[], 1, wrong, vec![]).unwrap_err();
        assert!(
            why.to_string().starts_with("ultra isn't a preset on"),
            "{why}"
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
