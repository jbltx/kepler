//! `kepler-player` plays a scene in a window, or without one. `--help` says how.

mod clock;
mod orbit;
mod picture;
mod player;
mod scene;
mod window;

use std::{path::PathBuf, process::ExitCode};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

const USED_WRONG: u8 = 2;

const USAGE: &str = "usage: kepler-player [options]

  --bodies <n>          how many bodies fall, 300 by default and at most 10000
  --frames <n>          plays this many ticks without a window, and says how long they took
  --screenshot <file>   writes the last of these frames as a PNG

In the window:
  Space   pause, and go on
  N       one tick
  R       start again
  B       throw a ball
  C       put the camera back
  Drag to turn the camera, scroll or pinch to zoom.";

#[derive(Debug, PartialEq)]
struct Options {
    bodies: u16,
    frames: Option<u64>,
    screenshot: Option<PathBuf>,
}

/// `None` for `--help`.
fn options(mut args: lexopt::Parser) -> std::result::Result<Option<Options>, lexopt::Error> {
    use lexopt::prelude::{Long, Short, ValueExt};
    let mut options = Options {
        bodies: 300,
        frames: None,
        screenshot: None,
    };
    while let Some(arg) = args.next()? {
        match arg {
            Long("bodies") => options.bodies = args.value()?.parse()?,
            Long("frames") => options.frames = Some(args.value()?.parse()?),
            Long("screenshot") => options.screenshot = Some(args.value()?.into()),
            Long("help") | Short('h') => return Ok(None),
            _ => return Err(arg.unexpected()),
        }
    }
    if options.bodies > scene::MOST_BODIES {
        return Err("--bodies can be at most 10000".into());
    }
    if options.frames == Some(0) {
        return Err("--frames needs at least 1".into());
    }
    if options.screenshot.is_some() && options.frames.is_none() {
        return Err("--screenshot needs --frames".into());
    }
    Ok(Some(options))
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
    let result = match options.frames {
        Some(frames) => picture::play(options.bodies, frames, options.screenshot.as_deref()),
        None => window::play(options.bodies),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> std::result::Result<Option<Options>, String> {
        options(lexopt::Parser::from_args(args)).map_err(|e| e.to_string())
    }

    #[test]
    fn options_that_make_no_sense_are_refused() {
        let good = parse(&["--frames", "9", "--screenshot", "a.png"]).unwrap();
        let want = Options {
            bodies: 300,
            frames: Some(9),
            screenshot: Some("a.png".into()),
        };
        assert_eq!(good, Some(want));
        for bad in [
            &["--screenshot", "a.png"][..],
            &["--frames", "0"],
            &["--bodies", "10001"],
            &["--bodies", "-1"],
            &["scene"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
