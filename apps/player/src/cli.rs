use crate::{
    Result, arena::ArenaShow, follow::Follow, hashes, orbit::Orbit, picture, scene, script, window,
};
use kepler_arena::{DOCUMENTS, Setup};
use std::{path::PathBuf, process::ExitCode, sync::Arc};

const USED_WRONG: u8 = 2;

const USAGE: &str = "usage: kepler-player [options]

  --bodies <n>          plays a pile of this many bodies instead of arena, at most 10000
  --frames <n>          plays this many ticks without a window, and says how long they took
  --script <file>       presses the keys of a playtest, such as games/arena/playtests/*.json
  --screenshot <file>   writes the last of these frames as a PNG
  --hashes <n>          plays with fixed keys, prints the state hash of each of this many ticks, and
                        draws nothing

In the window:
  W A S D      walk
  Left click   cast a fireball at the nearest goblin
  B            throw a ball, at a pile
  P            pause, and go on
  N            one tick
  Enter        start again
  C            put the camera back
  Scroll or pinch to zoom, drag to turn the camera around a pile.";

#[derive(Debug, PartialEq)]
struct Options {
    /// Of the pile. `None` plays arena.
    bodies: Option<u16>,
    frames: Option<u64>,
    script: Option<PathBuf>,
    screenshot: Option<PathBuf>,
    hashes: Option<u64>,
}

/// `None` for `--help`.
fn options(mut args: lexopt::Parser) -> std::result::Result<Option<Options>, lexopt::Error> {
    use lexopt::prelude::{Long, Short, ValueExt};
    let mut options = Options {
        bodies: None,
        frames: None,
        script: None,
        screenshot: None,
        hashes: None,
    };
    while let Some(arg) = args.next()? {
        match arg {
            Long("bodies") => options.bodies = Some(args.value()?.parse()?),
            Long("frames") => options.frames = Some(args.value()?.parse()?),
            Long("script") => options.script = Some(args.value()?.into()),
            Long("screenshot") => options.screenshot = Some(args.value()?.into()),
            Long("hashes") => options.hashes = Some(args.value()?.parse()?),
            Long("help") | Short('h') => return Ok(None),
            _ => return Err(arg.unexpected()),
        }
    }
    if options.bodies > Some(scene::MOST_BODIES) {
        return Err("--bodies can be at most 10000".into());
    }
    if options.frames == Some(0) {
        return Err("--frames needs at least 1".into());
    }
    if options.screenshot.is_some() && options.frames.is_none() {
        return Err("--screenshot needs --frames".into());
    }
    if options.script.is_some() && options.frames.is_none() {
        return Err("--script needs --frames".into());
    }
    if options.hashes.is_some() && options.frames.is_some() {
        return Err("--hashes draws no --frames".into());
    }
    Ok(Some(options))
}

pub fn run() -> ExitCode {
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
    let result = match (options.hashes, options.frames) {
        (Some(ticks), _) => print_hashes(options.bodies, ticks),
        (None, Some(frames)) => without_window(&options, frames),
        (None, None) => window::play(options.bodies),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn without_window(options: &Options, frames: u64) -> Result {
    let presses = options.script.as_deref().map(script::read).transpose()?;
    let presses = presses.unwrap_or_default();
    let screenshot = options.screenshot.as_deref();
    if let Some(bodies) = options.bodies {
        let pile = scene::Pile { bodies };
        return picture::play(pile, Orbit::new(bodies), &presses, frames, screenshot);
    }
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS)?);
    let follow = Follow::new(&setup);
    picture::play(ArenaShow::new(setup), follow, &presses, frames, screenshot)
}

fn print_hashes(bodies: Option<u16>, ticks: u64) -> Result {
    for hash in hashes::hashes(bodies, ticks)? {
        println!("{hash:016x}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> std::result::Result<Option<Options>, String> {
        options(lexopt::Parser::from_args(args)).map_err(|e| e.to_string())
    }

    #[test]
    fn options_that_make_no_sense_are_refused() {
        let good = parse(&[
            "--frames",
            "9",
            "--script",
            "a.json",
            "--screenshot",
            "a.png",
        ])
        .unwrap();
        let want = Options {
            bodies: None,
            frames: Some(9),
            script: Some("a.json".into()),
            screenshot: Some("a.png".into()),
            hashes: None,
        };
        assert_eq!(good, Some(want));
        for bad in [
            &["--screenshot", "a.png"][..],
            &["--script", "a.json"],
            &["--frames", "0"],
            &["--hashes", "9", "--frames", "9"],
            &["--bodies", "10001"],
            &["--bodies", "-1"],
            &["scene"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
