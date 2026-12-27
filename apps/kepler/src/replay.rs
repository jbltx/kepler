//! `kepler replay`: what a recorded run can answer.

use std::{fs, path::PathBuf, process::ExitCode};

use kepler_replay::{Replay, play, ugas::Input};
use lexopt::{Arg, Parser, ValueExt};

use crate::play::{DONE, FAILED, Failure, Script, exit, wrong};

const USAGE: &str = "usage: kepler replay <command>

  check <replay> --script <file>   plays a replay again. Each state hash and snapshot must be as
                                   recorded. The script gives the scene; its steps don't matter

Exit codes:
  0  the run is the same
  1  it isn't, or the replay comes from another build or content, or is damaged
  2  wrong arguments, or a script that can't run";

pub fn run(mut args: Parser) -> ExitCode {
    exit(parse(&mut args).and_then(check), "replay")
}

struct Check {
    replay: PathBuf,
    script: PathBuf,
}

fn parse(args: &mut Parser) -> Result<Option<Check>, Failure> {
    let (mut command, mut replay, mut script) = (None, None, None);
    while let Some(arg) = args.next()? {
        match arg {
            Arg::Long("help") | Arg::Short('h') => return Ok(None),
            Arg::Value(value) if command.is_none() => command = Some(value.string()?),
            Arg::Value(value) if replay.is_none() => replay = Some(PathBuf::from(value)),
            Arg::Long("script") => script = Some(PathBuf::from(args.value()?)),
            other => return Err(other.unexpected().into()),
        }
    }
    match command.as_deref() {
        None => Ok(None),
        Some("check") => Ok(Some(Check {
            replay: replay.ok_or_else(|| wrong("say which replay to check"))?,
            script: script.ok_or_else(|| wrong("say which script has the scene, with --script"))?,
        })),
        Some(other) => Err(wrong(format!("there is no command `{other}`"))),
    }
}

fn check(check: Option<Check>) -> Result<u8, Failure> {
    let Some(check) = check else {
        println!("{USAGE}");
        return Ok(DONE);
    };
    let script = Script::read(&check.script)?;
    let failed = |why: String| Failure(FAILED, format!("{}: {why}", check.replay.display()));
    let bytes = fs::read(&check.replay).map_err(|e| failed(e.to_string()))?;
    let replay = Replay::<Input>::from_bytes(&bytes).map_err(|e| failed(e.to_string()))?;
    replay
        .fits(&script.header()?)
        .map_err(|e| failed(e.to_string()))?;
    let seed = replay.header.seed;
    let game = script.start(seed)?;
    let fresh = || script.start(seed).expect("the scene started once");
    play(&replay, game, fresh).map_err(|e| failed(e.to_string()))?;
    println!(
        "the run is the same: {} ticks, {} snapshots",
        replay.ticks(),
        replay.snapshots.len()
    );
    Ok(DONE)
}
