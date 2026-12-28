//! `kepler play --script`: runs the steps of a script on a UGAS scene or on arena, and records a replay.

use std::{
    fmt,
    fs::{self, File},
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    process::ExitCode,
};

use kepler_replay::ugas::{Input, Scene, Ugas};
use kepler_replay::{Game, Recorder, Replay, is_replay};
use kepler_ugas::{AttributeId, Side, View};
use lexopt::{Arg, Parser, ValueExt};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::games::{self, Start};

const USAGE: &str =
    "usage: kepler play --script <file> [--game arena [--documents <folder>]] [--out <file>]

Runs the steps of a script and records them. A script is JSON:

  {\"seed\": 7,
   \"scene\": {\"effects\": [...], \"controllers\": [...],
             \"entities\": [{\"name\": \"hero\", \"controller\": \"GC_Hero\"}]},
   \"steps\": [{\"set\": {\"apply\": {\"effect\": \"GE_Burn\", \"to\": \"hero\"}}},
             {\"advance\": 60},
             {\"observe\": \"hero.Health\", \"expect\": 95}]}

  set        gives the scene an input: `apply` as above, or `cast`, such as
             {\"cast\": {\"ability\": \"GA_Fireball\", \"by\": \"goblin\", \"at\": \"hero\"}}
  advance    runs that many ticks, 60 a second
  observe    prints a value: <entity>.<attribute>, or <entity>.<attribute>.base.
             With `expect`, a different value fails. If names with dots make it mean two values,
             it is refused

A controller lists its abilities, and the scene has them, such as

  \"abilities\": [{\"name\": \"GA_Fireball\", \"cost\": \"GE_Cost\", \"cooldown\": \"GE_Cooldown\",
                 \"tasks\": [{\"wait\": 0.5}, {\"apply_to_target\": \"GE_Damage\"}]}]

A cost is an instant effect. A cooldown grants a tag below `Cooldown`.

  --game arena   plays arena instead. The script is a UGAS playtest, such as those in
                 games/arena/playtests: `set` presses keys, `advance` takes seconds, `observe`
                 prints the tick, and `expect` fails if an attribute or tag isn't as it says
  --documents <folder>
                 the documents of arena, if not those that this program was built with

  --out <file>   where the replay goes. Otherwise next to the script, as <script>.replay.
                 An older replay there is replaced. Any other file with something in it is kept,
                 also the script itself: then nothing runs

Exit codes:
  0  done
  1  a value wasn't the expected one. The replay is written
  2  wrong arguments, or a script that can't run. Nothing is written";

pub const DONE: u8 = 0;
pub const FAILED: u8 = 1;
pub const USED_WRONG: u8 = 2;

/// Ticks between two snapshots of a replay: 10 seconds.
pub const EVERY: u64 = 600;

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
    let played = parse(&mut args).and_then(|options| match options {
        Some(options) => (games::find(&options.game).map_err(wrong)?.play)(&options),
        None => {
            println!("{USAGE}");
            Ok(DONE)
        }
    });
    exit(played, "play")
}

pub struct Options {
    game: String,
    script: PathBuf,
    documents: Option<PathBuf>,
    out: Option<PathBuf>,
}

fn parse(args: &mut Parser) -> Result<Option<Options>, Failure> {
    let mut game = Ugas::NAME.to_owned();
    let (mut script, mut documents, mut out) = (None, None, None);
    while let Some(arg) = args.next()? {
        match arg {
            Arg::Long("help") | Arg::Short('h') => return Ok(None),
            Arg::Long("script") => script = Some(PathBuf::from(args.value()?)),
            Arg::Long("game") => game = args.value()?.string()?,
            Arg::Long("documents") => documents = Some(PathBuf::from(args.value()?)),
            Arg::Long("out") => out = Some(PathBuf::from(args.value()?)),
            other => return Err(other.unexpected().into()),
        }
    }
    let script = script.ok_or_else(|| wrong("say which script to play with --script <file>"))?;
    Ok(Some(Options {
        game,
        script,
        documents,
        out,
    }))
}

pub fn play<S: Start>(options: &Options) -> Result<u8, Failure> {
    let path = &options.script;
    let out = options.out.clone();
    let out = out.unwrap_or_else(|| path.with_extension("replay"));
    may_replace(&out)?;
    let played = S::play(path, options.documents.as_deref())?;
    write(&out, &played.replay)?;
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

pub fn write(out: &Path, replay: &Replay<impl Serialize>) -> Result<(), Failure> {
    let bytes = replay.to_bytes().map_err(wrong)?;
    fs::write(out, bytes).map_err(|e| Failure(FAILED, format!("{}: {e}", out.display())))
}

/// Refuses to write over a file that isn't a replay. A script is JSON and never starts like one, so
/// this keeps it under every name: through a link, or in other case on a Mac.
pub fn may_replace(out: &Path) -> Result<(), Failure> {
    let failed = |e: std::io::Error| wrong(format!("{}: {e}", out.display()));
    let kind = match fs::metadata(out) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        kind => kind.map_err(failed)?,
    };
    if kind.is_dir() {
        return Err(wrong(format!("{}: this is a folder", out.display())));
    }
    // A device or a pipe has nothing to lose, and reading it could wait forever.
    if !kind.is_file() {
        return Ok(());
    }
    let mut start = Vec::new();
    File::open(out)
        .and_then(|file| file.take(16).read_to_end(&mut start))
        .map_err(failed)?;
    if start.is_empty() || is_replay(&start) {
        return Ok(());
    }
    Err(wrong(format!(
        "{}: this file exists and isn't a replay, so it is kept. Name another one with --out <file>",
        out.display()
    )))
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, Failure> {
    let failed = |why: String| wrong(format!("{}: {why}", path.display()));
    let text = fs::read_to_string(path).map_err(|e| failed(e.to_string()))?;
    serde_json::from_str(&text).map_err(|e| failed(e.to_string()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    seed: u64,
    pub scene: Scene,
    #[serde(default)]
    steps: Vec<Step>,
}

/// One of `set`, `advance` or `observe`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    set: Option<Input>,
    advance: Option<u64>,
    observe: Option<String>,
    expect: Option<f64>,
}

/// What a step prints.
#[derive(Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Line {
    Observed {
        tick: u64,
        path: String,
        value: f64,
        /// Only if the value is another one.
        #[serde(skip_serializing_if = "Option::is_none")]
        expected: Option<f64>,
        /// The bound that keeps the value from the expected one, such as `held at the maximum 100
        /// by MaxHealth`.
        #[serde(skip_serializing_if = "Option::is_none")]
        held: Option<String>,
    },
    Refused {
        tick: u64,
        step: usize,
        refused: String,
    },
    /// An `observe` of a playtest.
    Label { tick: u64, label: String },
    /// An `expect` of a playtest that doesn't hold.
    Unexpected {
        tick: u64,
        step: usize,
        unexpected: String,
    },
}

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Observed {
                tick,
                path,
                value,
                expected,
                held,
            } => {
                write!(f, "@{tick} {path} = {value}")?;
                if let Some(expected) = expected {
                    write!(f, ", expected {expected}")?;
                }
                held.as_ref().map_or(Ok(()), |held| write!(f, ": {held}"))
            }
            Self::Refused {
                tick,
                step,
                refused,
            } => write!(f, "@{tick} step {step}: UGAS refused it: {refused}"),
            Self::Label { tick, label } => write!(f, "@{tick} {label}"),
            Self::Unexpected {
                tick,
                step,
                unexpected,
            } => write!(f, "@{tick} step {step}: {unexpected}"),
        }
    }
}

/// A script that ran.
pub struct Played<I> {
    pub replay: Replay<I>,
    /// What it printed.
    pub lines: Vec<Line>,
    /// How many values weren't the expected ones.
    pub wrong: usize,
}

impl Script {
    pub fn play(&self) -> Result<Played<Input>, Failure> {
        let seed = self.seed;
        let mut recorder = Recorder::new(self.start(seed)?, self.header(seed)?, EVERY);
        let lines = run_steps(&mut recorder, &self.steps)?;
        Played::end(recorder, lines)
    }
}

impl<I> Played<I> {
    pub fn end<G: Game<Input = I>>(
        recorder: Recorder<G>,
        lines: Vec<Line>,
    ) -> Result<Self, Failure> {
        let (replay, _) = recorder.finish().map_err(wrong)?;
        let is_wrong = |line: &&Line| {
            matches!(
                line,
                Line::Observed {
                    expected: Some(_),
                    ..
                } | Line::Unexpected { .. }
            )
        };
        Ok(Self {
            replay,
            wrong: lines.iter().filter(is_wrong).count(),
            lines,
        })
    }
}

/// Runs steps from the tick where the recorder is. Returns what they print.
pub fn run_steps(recorder: &mut Recorder<Ugas>, steps: &[Step]) -> Result<Vec<Line>, Failure> {
    let mut lines = Vec::new();
    for (number, step) in (1..).zip(steps) {
        let fail = |why: String| wrong(format!("step {number}: {why}"));
        let tick = recorder.tick();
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
                    lines.push(Line::Refused {
                        tick,
                        step: number,
                        refused: rejected.to_string(),
                    });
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
                let game = recorder.game();
                let value = game.observe(path).map_err(|e| fail(e.to_string()))?;
                let expected = expect.filter(|expected| *expected != value);
                lines.push(Line::Observed {
                    tick,
                    path: path.clone(),
                    value,
                    expected,
                    held: expected.and_then(|expected| held_in(game, path, expected)),
                });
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
    Ok(lines)
}

/// [`held`] for a path such as `hero.Health`. `None` for a Base Value: the engine keeps no
/// Base Value from before its clamp.
fn held_in(game: &Ugas, path: &str, expected: f64) -> Option<String> {
    // `observe` took the path, so only one split names a Current Value.
    path.match_indices('.').find_map(|(dot, _)| {
        let (name, attribute) = (&path[..dot], &path[dot + 1..]);
        let view = kepler_ugas::view(game.world(), game.entity(name)?)?;
        view.current(AttributeId::of(attribute))?;
        held(&view, attribute, expected)
    })
}

/// The bound that keeps the Current Value of an attribute from `expected`, such as `held at the
/// maximum 100 by MaxHealth`. The engine clamps without an error, so a script would only see
/// another number.
pub fn held(view: &View, attribute: &str, expected: f64) -> Option<String> {
    let clamp = view.clamp(AttributeId::of(attribute))?;
    let (side, beyond) = match clamp.side {
        Side::Max => ("maximum", expected > clamp.to),
        Side::Min => ("minimum", expected < clamp.to),
    };
    if !beyond {
        return None;
    }
    let mut held = format!("held at the {side} {}", clamp.to);
    let mut names = view.attributes();
    if let Some(by) = clamp
        .by
        .and_then(|id| names.find(|name| AttributeId::of(name) == id))
    {
        held += &format!(" by {by}");
    }
    Some(held)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> serde_json::Result<Script> {
        serde_json::from_str(text)
    }

    /// The lines as they are printed.
    fn lines(played: &Played<Input>) -> Vec<String> {
        played.lines.iter().map(ToString::to_string).collect()
    }

    const BURN: &str = r#"{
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
        parse(&BURN.replace("STEPS", steps)).unwrap()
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
            lines(&played),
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
    fn says_which_bound_holds_a_value() {
        let steps = r#"[{"set": {"apply": {"effect": "GE_Boost", "to": "hero"}}},
            {"observe": "hero.Health", "expect": 120},
            {"observe": "hero.Health", "expect": 90},
            {"observe": "hero.Mana", "expect": -30},
            {"observe": "hero.Mana", "expect": 200},
            {"observe": "hero.Health.base", "expect": 120}]"#;
        let attributes = r#"{"name": "Health", "base": 100.0, "max": 100.0},
            {"name": "Mana", "base": 50.0, "min": 0.0}"#;
        let boost = r#""effects": [{"name": "GE_Boost", "duration": {"seconds": 9.0},
            "modifiers": [{"attribute": "Health", "operation": "add", "value": 20.0},
                          {"attribute": "Mana", "operation": "add", "value": -80.0}]},"#;
        let text = BURN
            .replace("STEPS", steps)
            .replace(r#"{"name": "Health", "base": 100.0}"#, attributes)
            .replace(r#""effects": ["#, boost);
        let played = parse(&text).unwrap().play().unwrap();
        assert_eq!(
            lines(&played),
            [
                "@0 hero.Health = 100, expected 120: held at the maximum 100",
                // The bound doesn't keep it from 90.
                "@0 hero.Health = 100, expected 90",
                "@0 hero.Mana = 0, expected -30: held at the minimum 0",
                "@0 hero.Mana = 0, expected 200",
                "@0 hero.Health.base = 100, expected 120"
            ]
        );
        let json = serde_json::to_string(&played.lines[0]).unwrap();
        assert!(
            json.contains(r#""held":"held at the maximum 100""#),
            "{json}"
        );
        let json = serde_json::to_string(&played.lines[1]).unwrap();
        assert!(!json.contains("held"), "{json}");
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
            lines(&played)[0].starts_with("@0 step 2: UGAS refused it: a Base Value would not be")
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

    /// Adds a misspelled field to each object of a script that uses every type, one at a time.
    #[test]
    fn refuses_a_misspelled_field_anywhere() {
        let whole = serde_json::json!({
            "seed": 7,
            "scene": {
                "effects": [{"name": "GE_Burn", "duration": {"seconds": 3.0},
                             "period": {"seconds": 0.5, "execute_on_application": true},
                             "modifiers": [{"attribute": "Health", "operation": "add", "value": -5.0,
                                            "channel": "Fire"}],
                             "granted_tags": ["Cooldown.Burn"]}],
                "abilities": [{"name": "GA_Burn", "cooldown": "GE_Burn",
                               "tasks": [{"wait": 0.5}, {"apply_to_target": "GE_Burn"}]}],
                "controllers": [{"name": "GC_Hero", "abilities": ["GA_Burn"], "attributes": [
                    {"name": "Health", "base": 100.0, "min": 0.0, "max": 100.0}]}],
                "entities": [{"name": "hero", "controller": "GC_Hero"}]
            },
            "steps": [{"set": {"apply": {"effect": "GE_Burn", "to": "hero", "level": 2}}},
                      {"advance": 1},
                      {"observe": "hero.Health", "expect": 95.0},
                      {"set": {"cast": {"ability": "GA_Burn", "by": "hero", "at": "hero"}}}]
        });
        assert!(parse(&whole.to_string()).is_ok());
        for object in [
            "",
            "/scene",
            "/scene/effects/0",
            "/scene/effects/0/duration",
            "/scene/effects/0/period",
            "/scene/effects/0/modifiers/0",
            "/scene/abilities/0",
            "/scene/abilities/0/tasks/0",
            "/scene/controllers/0",
            "/scene/controllers/0/attributes/0",
            "/scene/entities/0",
            "/steps/0",
            "/steps/0/set",
            "/steps/0/set/apply",
            "/steps/1",
            "/steps/2",
            "/steps/3/set",
            "/steps/3/set/cast",
        ] {
            let mut typo = whole.clone();
            typo.pointer_mut(object).unwrap()["typo"] = 1.into();
            assert!(parse(&typo.to_string()).is_err(), "{object}");
        }
    }

    #[test]
    fn refuses_a_scene_that_cannot_start() {
        let text = BURN
            .replace("STEPS", "[]")
            .replace(r#""controller": "GC_Hero""#, r#""controller": "GC_Gone""#);
        let Err(Failure(code, why)) = parse(&text).unwrap().play() else {
            panic!("it played");
        };
        assert_eq!(code, USED_WRONG);
        assert_eq!(
            why,
            "the scene can't start: no controller is named `GC_Gone`"
        );
        assert!(parse(r#"{"seed": 1}"#).is_err());
    }
}
