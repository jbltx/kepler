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
    let settings = settings(&out, &screens, &mut renderer, gpu)?;
    let mut hud = Hud::new(gpu, Canvas::FORMAT, screens);
    let mut player = Player::new(show);
    let aspect = SIZE[0] as f32 / SIZE[1] as f32;
    controls.shape(aspect);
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
        // A seat that the script takes may bring another camera.
        controls.shape(aspect);
        let picture = player.picture();
        picture.aim(&mut controls, Duration::from_secs(1) / 60);
        controls.drive(Duration::from_secs(1) / 60);
        let frame = canvas.frame();
        renderer.draw_with_figures(
            gpu,
            &frame,
            &controls.view(),
            &picture.things,
            &[],
            &picture.figures,
        );
        renderer.complete()?;
        let world = hud::World {
            tags: &picture.tags,
            view: &controls.view(),
            occluders: &picture.things,
        };
        let mut values = player.values();
        settings.show(&mut values);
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

/// The game's settings, applied to `renderer`: the preset `out` names, with its menu open, or
/// else the game's default preset for this platform, as its first run in a window. A game
/// without presets keeps the renderer's plain defaults.
fn settings(
    out: &Out<'_>,
    screens: &[Screen],
    renderer: &mut Renderer,
    gpu: &Gpu,
) -> Result<Settings> {
    let mut settings = Settings::new(out.look.clone(), PLATFORM)?.with_menu(screens);
    if let Some(name) = out.preset {
        settings.pick(name)?;
        settings.open = true;
    }
    settings.apply(renderer, gpu, out.post);
    Ok(settings)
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

    /// A look with a post effect, and two presets.
    const LOOK: [(&str, &str); 2] = [
        ("post.toml", "[[stage]]\nuse = \"tone_map\"\n"),
        (
            "presets.toml",
            "[preset.high]\nsamples = 4\n\n[preset.low]\nsamples = 1\n",
        ),
    ];

    /// On a device that draws nothing, so that it also runs on CI. wgpu still checks each call.
    #[test]
    fn a_project_and_its_screens_are_drawn_and_saved() {
        let folder = std::env::temp_dir().join(format!("kepler-picture-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let screenshot = folder.join("a.png");
        let presses = [Press {
            tick: 1,
            key: "Key.K".into(),
            down: true,
        }];
        let hud = r#"{"kind": "Screen", "name": "Hud", "root": {"text": "Offset {drift.offset}"}}"#;
        // As the window has it, and with a preset and its menu.
        let look = Look::from_files(&LOOK);
        for preset in [None, Some("low")] {
            let out = Out {
                look: &look,
                screenshot: Some(&screenshot),
                replay: None,
                post: true,
                preset,
            };
            let (show, drive) = crate::drive::neutral();
            let screens = show.screens(&[("ui/hud.json", hud)]).unwrap();
            play(&Gpu::noop(), show, drive, &presses, 3, out, screens).unwrap();
            assert!(std::fs::metadata(&screenshot).unwrap().len() > 0);
        }
        let wrong = Out {
            look: &look,
            screenshot: None,
            replay: None,
            post: false,
            preset: Some("ultra"),
        };
        let (show, drive) = crate::drive::neutral();
        let why = play(&Gpu::noop(), show, drive, &[], 1, wrong, vec![]).unwrap_err();
        assert!(
            why.to_string().starts_with("ultra isn't a preset on"),
            "{why}"
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// Without `--preset`, frames draw with the game's default preset, as its first run in a
    /// window does, with the menu closed. Before, they drew with the renderer's plain defaults.
    #[test]
    fn without_a_preset_frames_draw_with_the_default_one() {
        let gpu = Gpu::noop();
        let look = Look::from_files(&[
            ("post.toml", "[[stage]]\nuse = \"tone_map\"\n"),
            (
                "presets.toml",
                "[preset.fine]\nsamples = 4\nshadow_views = 20\nshadow_pages = 1\n",
            ),
        ]);
        let out = |look| Out {
            look,
            screenshot: None,
            replay: None,
            post: true,
            preset: None,
        };
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        let plain = (renderer.samples(), renderer.shadow_budget().views);
        let picked = settings(&out(&look), &[], &mut renderer, &gpu).unwrap();
        assert_eq!((picked.preset(), picked.open), (Some("fine"), false));
        let shown = (renderer.samples(), renderer.shadow_budget().views);
        assert_eq!(shown, (4, 20));
        // A game without presets keeps the plain defaults.
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        let picked = settings(&out(&Look::plain()), &[], &mut renderer, &gpu).unwrap();
        assert_eq!(picked.preset(), None);
        let shown = (renderer.samples(), renderer.shadow_budget().views);
        assert_eq!(shown, plain);
        assert!(!renderer.has_post());
    }
}
