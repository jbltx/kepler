//! `kepler play --script`: runs the steps of a script on a UGAS scene and records a replay.

use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use kepler_replay::ugas::{Input, Scene, Ugas};
use kepler_replay::{Header, Recorder, Replay};
use lexopt::{Arg, Parser};
use serde::Deserialize;

const USAGE: &str = "usage: kepler play --script <file> [--out <file>]

Runs the steps of a script and records them. A script is JSON:

  {\"seed\": 7,
   \"scene\": {\"effects\": [...], \"controllers\": [...],
             \"entities\": [{\"name\": \"hero\", \"controller\": \"GC_Hero\"}]},
   \"steps\": [{\"set\": {\"apply\": {\"effect\": \"GE_Burn\", \"to\": \"hero\"}}},
             {\"advance\": 60},
             {\"observe\": \"hero.Health\", \"expect\": 95}]}

  set        gives the scene an input
  advance    runs that many ticks, 60 a second
  observe    prints a value: <entity>.<attribute>, or <entity>.<attribute>.base.
             With `expect`, a different value fails

  --out <file>   where the replay goes. Otherwise next to the script, as <script>.replay

Exit codes:
  0  done
  1  a value wasn't the expected one. The replay is written
  2  wrong arguments, or a script that can't run. Nothing is written";

pub const DONE: u8 = 0;
pub const FAILED: u8 = 1;
pub const USED_WRONG: u8 = 2;

/// Ticks between two snapshots of a replay: 10 seconds.
const EVERY: u64 = 600;

/// Why a command ends early, and its exit code.
#[derive(Debug)]
pub struct Failure(pub u8, pub String);

pub fn wrong(why: impl ToString) -> Failure {
    Failure(USED_WRONG, why.to_string())
}

impl From<lexopt::Error> for Failure {
    fn from(e: lexopt::Error) -> Self {
        wrong(e)
    }
}

/// Prints the failure, and gives its exit code.
pub fn exit(result: Result<u8, Failure>, command: &str) -> ExitCode {
    ExitCode::from(result.unwrap_or_else(|Failure(code, why)| {
        eprintln!("{why}");
        if code == USED_WRONG {
            eprintln!("Run `kepler {command} --help` for how to use it.");
        }
        code
    }))
}

pub fn run(mut args: Parser) -> ExitCode {
    exit(parse(&mut args).and_then(play), "play")
}

struct Options {
    script: PathBuf,
    out: Option<PathBuf>,
}

fn parse(args: &mut Parser) -> Result<Option<Options>, Failure> {
    let (mut script, mut out) = (None, None);
    while let Some(arg) = args.next()? {
        match arg {
            Arg::Long("help") | Arg::Short('h') => return Ok(None),
            Arg::Long("script") => script = Some(PathBuf::from(args.value()?)),
            Arg::Long("out") => out = Some(PathBuf::from(args.value()?)),
            other => return Err(other.unexpected().into()),
        }
    }
    let script = script.ok_or_else(|| wrong("say which script to play with --script <file>"))?;
    Ok(Some(Options { script, out }))
}

fn play(options: Option<Options>) -> Result<u8, Failure> {
    let Some(Options { script: path, out }) = options else {
        println!("{USAGE}");
        return Ok(DONE);
    };
    let script = Script::read(&path)?;
    let played = script.play()?;
    let out = out.unwrap_or_else(|| path.with_extension("replay"));
    let bytes = played.replay.to_bytes().map_err(wrong)?;
    fs::write(&out, bytes).map_err(|e| Failure(FAILED, format!("{}: {e}", out.display())))?;
    for line in &played.lines {
        println!("{line}");
    }
    println!(
        "recorded {} ticks in {}",
        played.replay.ticks(),
        out.display()
    );
    Ok(if played.wrong == 0 { DONE } else { FAILED })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    pub seed: u64,
    pub scene: Scene,
    #[serde(default)]
    steps: Vec<Step>,
}

/// One of `set`, `advance` or `observe`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    set: Option<Input>,
    advance: Option<u64>,
    observe: Option<String>,
    expect: Option<f64>,
}

/// A script that ran.
pub struct Played {
    pub replay: Replay<Input>,
    /// What it printed.
    pub lines: Vec<String>,
    /// How many values weren't the expected ones.
    pub wrong: usize,
}

impl Script {
    pub fn read(path: &Path) -> Result<Self, Failure> {
        let text =
            fs::read_to_string(path).map_err(|e| wrong(format!("{}: {e}", path.display())))?;
        Self::parse(&text).map_err(|why| wrong(format!("{}: {why}", path.display())))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| e.to_string())
    }

    /// What a replay of this script depends on.
    pub fn header(&self) -> Result<Header, Failure> {
        Ok(Header {
            build: kepler_replay::build(),
            content: self.scene.hash().map_err(wrong)?,
            scripts: 0,
            seed: self.seed,
        })
    }

    /// The scene at tick 0.
    pub fn start(&self, seed: u64) -> Result<Ugas, Failure> {
        Ugas::new(&self.scene, seed).map_err(|e| wrong(format!("the scene can't start: {e}")))
    }

    pub fn play(&self) -> Result<Played, Failure> {
        let mut recorder = Recorder::new(self.start(self.seed)?, self.header()?, EVERY);
        let mut lines = Vec::new();
        let mut wrong_values = 0;
        for (number, step) in (1..).zip(&self.steps) {
            let fail = |why: String| wrong(format!("step {number}: {why}"));
            let at = recorder.tick();
            match step {
                Step {
                    set: Some(input),
                    advance: None,
                    observe: None,
                    expect: None,
                } => {
                    recorder
                        .input(input.clone())
                        .map_err(|e| fail(e.to_string()))?;
                    if let Some(rejected) = recorder.game().rejected() {
                        lines.push(format!("@{at} step {number}: UGAS refused it: {rejected}"));
                    }
                }
                Step {
                    set: None,
                    advance: Some(ticks),
                    observe: None,
                    expect: None,
                } => recorder.advance(*ticks).map_err(|e| fail(e.to_string()))?,
                Step {
                    set: None,
                    advance: None,
                    observe: Some(path),
                    expect,
                } => {
                    let value = recorder
                        .game()
                        .observe(path)
                        .map_err(|e| fail(e.to_string()))?;
                    match expect {
                        Some(expected) if *expected != value => {
                            wrong_values += 1;
                            lines.push(format!("@{at} {path} = {value}, expected {expected}"));
                        }
                        _ => lines.push(format!("@{at} {path} = {value}")),
                    }
                }
                _ => {
                    return Err(fail(
                        "a step has one of `set`, `advance` or `observe`, and `expect` only \
                         with `observe`"
                            .into(),
                    ));
                }
            }
        }
        let (replay, _) = recorder.finish().map_err(|e| wrong(e.to_string()))?;
        Ok(Played {
            replay,
            lines,
            wrong: wrong_values,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const BURN: &str = r#"{
        "seed": 7,
        "scene": {
            "effects": [{"name": "GE_Burn", "duration": {"seconds": 3.0}, "period": {"seconds": 0.5},
                         "modifiers": [{"attribute": "Health", "operation": "add", "value": -5.0}]},
                        {"name": "GE_Huge", "modifiers": [{"attribute": "Health", "operation": "multiply", "value": 1e300}]}],
            "controllers": [{"name": "GC_Hero", "attributes": [{"name": "Health", "base": 100.0}]}],
            "entities": [{"name": "hero", "controller": "GC_Hero"}]
        },
        "steps": STEPS
    }"#;

    fn script(steps: &str) -> Script {
        Script::parse(&BURN.replace("STEPS", steps)).unwrap()
    }

    fn failure(steps: &str) -> String {
        match script(steps).play() {
            Err(Failure(code, why)) => {
                assert_eq!(code, USED_WRONG);
                why
            }
            Ok(_) => panic!("it played"),
        }
    }

    #[test]
    fn plays_the_steps_and_records_them() {
        let played = script(
            r#"[{"set": {"apply": {"effect": "GE_Burn", "to": "hero"}}},
                {"observe": "hero.Health", "expect": 100},
                {"advance": 31},
                {"observe": "hero.Health", "expect": 95},
                {"observe": "hero.Health.base", "expect": 90}]"#,
        )
        .play()
        .unwrap();
        assert_eq!(
            played.lines,
            [
                "@0 hero.Health = 100",
                "@31 hero.Health = 95",
                "@31 hero.Health.base = 95, expected 90"
            ]
        );
        assert_eq!(played.wrong, 1);
        assert_eq!(played.replay.ticks(), 31);
        assert_eq!(played.replay.inputs.len(), 1);
    }

    #[test]
    fn says_what_ugas_refused() {
        let played = script(
            r#"[{"set": {"apply": {"effect": "GE_Huge", "to": "hero"}}},
                {"set": {"apply": {"effect": "GE_Huge", "to": "hero"}}}]"#,
        )
        .play()
        .unwrap();
        assert_eq!(played.lines.len(), 1);
        assert!(
            played.lines[0].starts_with("@0 step 2: UGAS refused it: a Base Value would not be")
        );
        assert_eq!(played.replay.inputs.len(), 2);
    }

    #[test]
    fn names_the_step_that_cannot_run() {
        assert_eq!(
            failure(r#"[{"advance": 1}, {"observe": "hero.Mana"}]"#),
            "step 2: `hero.Mana` is no value: write <entity>.<attribute>, or \
             <entity>.<attribute>.base"
        );
        assert_eq!(
            failure(r#"[{"set": {"apply": {"effect": "GE_Burn", "to": "ada"}}}]"#),
            "step 1: no entity is named `ada`"
        );
        let two = "step 1: a step has one of `set`, `advance` or `observe`, and `expect` only \
                   with `observe`";
        assert_eq!(
            failure(r#"[{"advance": 1, "observe": "hero.Health"}]"#),
            two
        );
        assert_eq!(failure(r#"[{"advance": 1, "expect": 3}]"#), two);
        assert_eq!(failure("[{}]"), two);
    }

    #[test]
    fn refuses_a_scene_that_cannot_start() {
        let text = BURN
            .replace("STEPS", "[]")
            .replace(r#""controller": "GC_Hero""#, r#""controller": "GC_Gone""#);
        let Err(Failure(code, why)) = Script::parse(&text).unwrap().play() else {
            panic!("it played");
        };
        assert_eq!(code, USED_WRONG);
        assert_eq!(
            why,
            "the scene can't start: no controller is named `GC_Gone`"
        );
        assert!(Script::parse(r#"{"seed": 1}"#).is_err());
    }
}
