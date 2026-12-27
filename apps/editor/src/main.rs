//! `kepler-editor` shows a recorded run: any tick, and the values of any body. `--help` says how.
//!
//! It only reads. It runs its own copy of the simulation, and nothing here changes a tick.

mod draw;
mod editor;
mod orbit;
mod painter;
mod picture;
mod scene;
mod scrubber;
mod show;
mod window;

use std::{path::PathBuf, process::ExitCode};

type Failure = Box<dyn std::error::Error>;

const USED_WRONG: u8 = 2;
const MOST_TICKS: u64 = 36_000;

const USAGE: &str = "usage: kepler-editor [options]

It records a pile that falls, and opens it. It can't open a replay file yet.

  --bodies <n>          how many bodies fall, 300 by default and at most 2000
  --ticks <n>           how long the run is, 600 by default and at most 36000
  --memory <MB>         for snapshots, 256 by default. Less makes jumps slower
  --theme <light|dark>  instead of the one of the system
  --frames <n>          plays this many ticks without a window, and says how long they and jumps took
  --screenshot <file>   writes the last of these frames as a PNG
  --select <n>          selects this row of the list, from 0

In the window:
  Space           play and pause
  Left, Right     one tick back and forward
  Home, End       first and last tick
  C               put the camera back
  Click a body to see its values. Drag to turn the camera, scroll or pinch to zoom.";

#[derive(Debug, PartialEq)]
struct Options {
    bodies: u16,
    ticks: u64,
    memory: usize,
    theme: Option<egui::Theme>,
    frames: Option<u64>,
    screenshot: Option<PathBuf>,
    select: Option<usize>,
}

/// `None` for `--help`.
fn options(mut args: lexopt::Parser) -> Result<Option<Options>, lexopt::Error> {
    use lexopt::prelude::{Long, Short, ValueExt};
    let mut options = Options {
        bodies: 300,
        ticks: 600,
        memory: 256,
        theme: None,
        frames: None,
        screenshot: None,
        select: None,
    };
    while let Some(arg) = args.next()? {
        match arg {
            Long("bodies") => options.bodies = args.value()?.parse()?,
            Long("ticks") => options.ticks = args.value()?.parse()?,
            Long("memory") => options.memory = args.value()?.parse()?,
            Long("theme") => {
                options.theme = Some(match args.value()?.to_str() {
                    Some("light") => egui::Theme::Light,
                    Some("dark") => egui::Theme::Dark,
                    _ => return Err("--theme is light or dark".into()),
                });
            }
            Long("frames") => options.frames = Some(args.value()?.parse()?),
            Long("screenshot") => options.screenshot = Some(args.value()?.into()),
            Long("select") => options.select = Some(args.value()?.parse()?),
            Long("help") | Short('h') => return Ok(None),
            _ => return Err(arg.unexpected()),
        }
    }
    if options.bodies > scene::MOST_BODIES {
        return Err("--bodies can be at most 2000".into());
    }
    if !(1..=MOST_TICKS).contains(&options.ticks) {
        return Err("--ticks is from 1 to 36000".into());
    }
    if options.frames.is_some_and(|n| n == 0 || n > options.ticks) {
        return Err("--frames is from 1 to the --ticks of the run".into());
    }
    if options.frames.is_none() && (options.screenshot.is_some() || options.select.is_some()) {
        return Err("--screenshot and --select need --frames".into());
    }
    Ok(Some(options))
}

fn run(options: &Options) -> Result<(), Failure> {
    let limit = options.memory.saturating_mul(1_000_000);
    let run = scene::record(options.bodies, options.ticks, limit)?;
    let editor = editor::Editor::new(run);
    match options.frames {
        Some(frames) => picture::draw(editor, frames, options),
        None => window::open(editor, options.theme),
    }
}

fn main() -> ExitCode {
    let options = match options(lexopt::Parser::from_env()) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("{e}\n\n{USAGE}");
            return ExitCode::from(USED_WRONG);
        }
    };
    if let Err(e) = run(&options) {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Option<Options>, String> {
        options(lexopt::Parser::from_args(args)).map_err(|e| e.to_string())
    }

    #[test]
    fn options_that_make_no_sense_are_refused() {
        let good = parse(&["--frames", "9", "--select", "3", "--theme", "light"]);
        let good = good.unwrap().unwrap();
        assert_eq!((good.frames, good.select), (Some(9), Some(3)));
        assert_eq!(good.theme, Some(egui::Theme::Light));
        for bad in [
            &["--screenshot", "a.png"][..],
            &["--select", "1"],
            &["--frames", "0"],
            &["--frames", "601"],
            &["--ticks", "0"],
            &["--ticks", "36001"],
            &["--bodies", "2001"],
            &["--theme", "pink"],
            &["run.krpl"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
