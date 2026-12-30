//! `kepler-render-samples` shows the samples of the renderer. `--help` says how. As wasm it runs on
//! the page of `web/index.html`, see `page.rs`.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    match cli::run(std::env::args_os().skip(1)) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// The page calls the functions in `page.rs` instead.
#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(target_arch = "wasm32")]
mod page;

#[cfg(not(target_arch = "wasm32"))]
mod cli {
    use kepler_render::{Canvas, Gpu};
    use kepler_render_samples::{Drawer, Result, State, bench, samples, window};
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::process::ExitCode;

    const HELP: &str = "\
Shows one feature of the renderer per sample.

    kepler-render-samples                   lists the samples
    kepler-render-samples <sample>          shows one in a window
    kepler-render-samples <sample> --picture <file.png> [--size 1280x720] [--stats]
                                            draws its key frame with the panel, without a window,
                                            and with the stats of that frame if asked
    kepler-render-samples [<sample>] --bench
                                            measures a frame of each, or of one, at 1920 x 1080,
                                            and fails if a stage or a frame is over its budget
        --raw                               prints only the milliseconds of each case, and judges
                                            no budget, for `cargo xtask frames`
        --size 640x360                      at this size instead, only with --raw
        --frames <n> --tries <n>            frames in a row per try, and tries per case: the
                                            fastest try counts. 30 and 5 by default
        --cpu                               counts the processor time of all threads, for a
                                            software rasterizer, on Linux. Only with --raw
        --trace                             also prints a line for each frame measured: the
                                            processor time of its draw, what culling chose and
                                            what the card said of it, and each pass's time

In the window: 1 to 9 switch, Tab splits the screen, [ ] and ; ' turn the dials, H hides the
panel, F hides the stats, drag turns the camera. In a browser: samples/render/web/run.mjs.
";

    enum Command {
        List,
        Show(String),
        Picture(String, PathBuf, [u32; 2], bool),
        Bench(Option<String>, bench::Plan, bool),
    }

    fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Option<Command>> {
        use lexopt::prelude::*;
        let mut parser = lexopt::Parser::from_args(args);
        let (mut name, mut picture, mut size, mut bench) = (None, None, None, false);
        let (mut plan, mut raw, mut stats) = (bench::Plan::default(), false, false);
        while let Some(arg) = parser.next()? {
            match arg {
                Value(value) if name.is_none() => name = Some(value.string()?),
                Long("picture") => picture = Some(PathBuf::from(parser.value()?)),
                Long("size") => size = Some(size_of(&parser.value()?.string()?)?),
                Long("bench") => bench = true,
                Long("stats") => stats = true,
                Long("raw") => raw = true,
                Long("cpu") => plan.cpu = true,
                Long("trace") => plan.trace = true,
                Long("frames") => plan.frames = count(&parser.value()?.string()?)?,
                Long("tries") => plan.tries = count(&parser.value()?.string()?)?,
                Short('h') | Long("help") => return Ok(None),
                _ => return Err(arg.unexpected().into()),
            }
        }
        if !bench && (raw || plan != bench::Plan::default()) {
            return Err("--raw, --frames, --tries, --cpu and --trace need --bench".into());
        }
        if bench && (size.is_some() || plan.cpu) && !raw {
            // The budgets hold for the time on a graphics card, at one size.
            return Err("--bench --size and --bench --cpu need --raw".into());
        }
        Ok(Some(match (name, picture, bench) {
            (name, None, true) => {
                plan.size = size.unwrap_or(bench::SIZE);
                Command::Bench(name, plan, raw)
            }
            (Some(name), Some(path), false) => {
                Command::Picture(name, path, size.unwrap_or([1280, 720]), stats)
            }
            (None, Some(_), _) => return Err("--picture needs a sample".into()),
            (Some(_), Some(_), true) => return Err("either --picture or --bench".into()),
            (Some(name), None, false) => Command::Show(name),
            (None, None, false) => Command::List,
        }))
    }

    fn size_of(text: &str) -> Result<[u32; 2]> {
        let wrong = || format!("--size wants a size such as 1280x720, not `{text}`");
        let (w, h) = text.split_once('x').ok_or_else(wrong)?;
        let [w, h] = [w, h].map(|n| n.parse::<u32>().ok().filter(|n| (16..=8192).contains(n)));
        Ok([w.ok_or_else(wrong)?, h.ok_or_else(wrong)?])
    }

    fn count(text: &str) -> Result<u32> {
        let n = text.parse::<u32>().ok().filter(|n| (1..=1000).contains(n));
        Ok(n.ok_or_else(|| format!("wants a number from 1 to 1000, not `{text}`"))?)
    }

    pub fn run(args: impl IntoIterator<Item = OsString>) -> Result<ExitCode> {
        let Some(command) = parse(args)? else {
            print!("{HELP}");
            return Ok(ExitCode::SUCCESS);
        };
        match command {
            Command::List => {
                for s in samples::all() {
                    println!("{:<14} {}", s.name, s.about);
                }
            }
            Command::Show(name) => window::show(samples::find(&name)?)?,
            Command::Picture(name, path, size, stats) => picture(&name, &path, size, stats)?,
            Command::Bench(name, plan, true) => {
                let m = bench::measure(name.as_deref(), plan)?;
                // Apart from the times, which a program reads.
                eprint_trace(&m.trace);
                print!("{}", bench::raw(&m.cases, &m.times, &m.gpu, plan.size));
            }
            Command::Bench(name, plan, false) => {
                let m = bench::measure(name.as_deref(), plan)?;
                eprint_trace(&m.trace);
                let (table, fits) = bench::verdict(&m.cases, &m.times, &m.gpu);
                print!("{table}");
                if !fits {
                    eprintln!("a frame or a stage takes longer than its budget");
                    return Ok(ExitCode::FAILURE);
                }
            }
        }
        Ok(ExitCode::SUCCESS)
    }

    fn eprint_trace(lines: &[String]) {
        for line in lines {
            eprintln!("{line}");
        }
    }

    /// Frames before the picture, so that the history of stages such as GTAO has settled.
    const SETTLE: u32 = 8;

    /// With `stats`, the frames come one after the other as fast as they can, each waiting for
    /// the one before, and the stats are those of the last.
    fn picture(name: &str, path: &std::path::Path, size: [u32; 2], stats: bool) -> Result {
        use kepler_render_samples::readout::{Clock, ms};
        use web_time::Instant;
        let sample = samples::find(name)?;
        let gpu = pollster::block_on(Gpu::new())?;
        let canvas = Canvas::new(&gpu, size);
        let mut drawer = Drawer::new(&gpu, Canvas::FORMAT);
        let state = State::new(&sample);
        drawer.set(&gpu, &sample, &state);
        drawer.set_measured(&gpu, stats);
        let mut clock = Clock::new(Instant::now());
        for _ in 0..SETTLE {
            let now = Instant::now();
            if let Some((at, interval, cpu)) = clock.start(now) {
                drawer.tick(at, interval, cpu);
            }
            drawer.draw(
                &gpu,
                &canvas.frame(),
                &sample,
                &state,
                sample.key_time,
                Some(1.0),
            );
            clock.drawn(now, ms(now.elapsed()));
            gpu.wait()?;
        }
        if stats {
            drawer.draw_stats(&gpu, &canvas.frame(), 1.0);
        }
        let rgba = canvas.read(&gpu)?;
        let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), size[0], size[1]);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&rgba)?;
        if let Some(e) = drawer.error() {
            return Err(format!("drawn without post effects: {e}").into());
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn args(text: &str) -> Vec<OsString> {
            text.split_whitespace().map(OsString::from).collect()
        }

        #[test]
        fn each_command_and_its_mistakes() {
            assert!(matches!(parse(args("")).unwrap(), Some(Command::List)));
            assert!(parse(args("--help")).unwrap().is_none());
            assert!(
                matches!(parse(args("bloom")).unwrap(), Some(Command::Show(n)) if n == "bloom")
            );
            assert!(matches!(
                parse(args("--bench")).unwrap(),
                Some(Command::Bench(None, plan, false)) if plan == bench::Plan::default()
            ));
            assert!(matches!(
                parse(args("bloom --bench")).unwrap(),
                Some(Command::Bench(Some(n), _, false)) if n == "bloom"
            ));
            let Some(Command::Bench(None, plan, true)) = parse(args(
                "--bench --raw --size 640x360 --frames 4 --tries 2 --cpu",
            ))
            .unwrap() else {
                panic!("a raw bench");
            };
            assert_eq!(
                plan,
                bench::Plan {
                    size: [640, 360],
                    frames: 4,
                    tries: 2,
                    cpu: true,
                    trace: false,
                }
            );
            assert!(matches!(
                parse(args("street --bench --trace")).unwrap(),
                Some(Command::Bench(Some(_), plan, false)) if plan.trace
            ));
            assert!(parse(args("street --trace")).is_err());
            assert!(parse(args("--bench --size 640x360")).is_err());
            assert!(parse(args("--bench --cpu")).is_err());
            assert!(parse(args("--raw")).is_err());
            assert!(parse(args("bloom --frames 3")).is_err());
            assert!(parse(args("--bench --frames 0")).is_err());
            assert!(parse(args("--bench --tries many")).is_err());
            let Some(Command::Picture(n, path, size, stats)) =
                parse(args("bloom --picture a.png --size 640x360")).unwrap()
            else {
                panic!("a picture");
            };
            assert_eq!(
                (n.as_str(), path, size, stats),
                ("bloom", "a.png".into(), [640, 360], false)
            );
            assert!(matches!(
                parse(args("bloom --picture a.png --stats")).unwrap(),
                Some(Command::Picture(_, _, _, true))
            ));
            assert!(parse(args("--picture a.png")).is_err());
            assert!(parse(args("bloom --picture a.png --bench")).is_err());
            assert!(parse(args("bloom --size 0x9")).is_err());
            assert!(parse(args("bloom --size wide")).is_err());
            assert!(parse(args("bloom --loud")).is_err());
        }

        #[test]
        fn the_help_and_the_list_need_no_graphics_card() {
            assert_eq!(run(args("--help")).unwrap(), ExitCode::SUCCESS);
            assert_eq!(run(args("")).unwrap(), ExitCode::SUCCESS);
            assert!(run(args("nothing --picture x.png")).is_err());
        }
    }
}
