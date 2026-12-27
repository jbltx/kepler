//! `kepler replay`: what a recorded run can answer.

use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use kepler_replay::ugas::{Input, Operation, Ugas};
use kepler_replay::why::{Applied, Cause, Clamp, Side, Unexplained, Why, why};
use kepler_replay::{
    Differences, Diverged, Fork, Header, Place, Reading, Replay, Value, compare, differences, play,
    seek,
};
use lexopt::{Arg, Parser, ValueExt};
use serde_json::json;

use crate::play::{
    DONE, EVERY, FAILED, Failure, Played, Script, Step, exit, may_replace, read_json, run_steps,
    write, wrong,
};
use crate::show::{self, Format};

const USAGE: &str = "usage: kepler replay <command>

  check <replay> --script <file>
      plays a replay again. Each state hash and snapshot must be as recorded

  branch <replay> @<tick> --script <file> [--scene <file>] [--steps <file>] [--out <file>]
      goes on from a tick in another way, and records that. The inputs that the run had at the tick
      stay
      --scene <file>   a script with the scene to go on with, such as a copy with more damage.
                       Entities and base values can't change: they are in the state
      --steps <file>   a JSON array of steps, as in a script. They come instead of the inputs that
                       the run had later. Without it, those come again
      --out <file>     otherwise next to the replay, as <replay>@<tick>.replay. Files are kept as
                       in `kepler play`, and so is the replay itself

  diff <a> <b> [--script <file>] [--script <file>]
      finds the first tick whose states differ, and with the script also what differs there. If the
      runs have different scenes, give the script of a, then that of b

  why <replay> <entity>.<attribute> @<tick> --script <file> [--changes <n>]
      explains a value: what changed the base value, what active effects make of it, what holds it
      at a bound, and which input, ability and effect is behind each. A change has the first tick
      that shows it, so what tick 41 did is at tick 42
      --changes <n>   shows the last <n> changes of the base value, 10 without it. The others are
                      counted

A script only gives the scene that the run was recorded with. Its own steps don't matter.

  --json   prints one line of JSON. Errors stay text

Exit codes:
  0  done. For check and diff: the runs are the same
  1  they aren't, or a value of a branch wasn't the expected one. Or a replay comes from another
     build or content, or is damaged
  2  wrong arguments, or a script that can't run";

/// So many changes of a base value are still quick to read.
const CHANGES: usize = 10;

pub fn run(mut args: Parser) -> ExitCode {
    exit(parse(&mut args).and_then(answer), "replay")
}

enum Command {
    Help,
    Check {
        replay: PathBuf,
        script: PathBuf,
    },
    Branch(Branch),
    Diff {
        replays: [PathBuf; 2],
        scripts: Vec<PathBuf>,
    },
    Why {
        replay: PathBuf,
        path: String,
        tick: u64,
        script: PathBuf,
        changes: usize,
    },
}

struct Branch {
    replay: PathBuf,
    tick: u64,
    script: PathBuf,
    scene: Option<PathBuf>,
    steps: Option<PathBuf>,
    out: Option<PathBuf>,
}

fn parse(args: &mut Parser) -> Result<(Command, Format), Failure> {
    let mut format = Format::Text;
    let (mut command, mut files) = (None, Vec::<PathBuf>::new());
    let (mut tick, mut scripts) = (None, Vec::<PathBuf>::new());
    let (mut scene, mut steps, mut out) = (None, None, None);
    let (mut value_path, mut changes) = (None, None);
    while let Some(arg) = args.next()? {
        let name = command.as_deref().unwrap_or_default();
        let (branches, diffs, asks) = (name == "branch", name == "diff", name == "why");
        match arg {
            Arg::Long("help") | Arg::Short('h') => return Ok((Command::Help, format)),
            Arg::Long("json") => format = Format::Json,
            Arg::Value(value) if command.is_none() => command = Some(value.string()?),
            Arg::Value(value) if asks && files.len() == 1 && value_path.is_none() => {
                value_path = Some(value.string()?);
            }
            Arg::Value(value) if (branches || asks) && files.len() == 1 && tick.is_none() => {
                tick = Some(parse_tick(&value.string()?)?);
            }
            Arg::Value(value) if files.len() < if diffs { 2 } else { 1 } => {
                files.push(value.into());
            }
            Arg::Long("script") if scripts.len() < if diffs { 2 } else { 1 } => {
                scripts.push(args.value()?.into());
            }
            Arg::Long("scene") if branches => scene = Some(PathBuf::from(args.value()?)),
            Arg::Long("steps") if branches => steps = Some(PathBuf::from(args.value()?)),
            Arg::Long("out") if branches => out = Some(PathBuf::from(args.value()?)),
            Arg::Long("changes") if asks => changes = Some(args.value()?.parse()?),
            other => return Err(other.unexpected().into()),
        }
    }
    let mut files = files.into_iter();
    let mut file = |why| files.next().ok_or_else(|| wrong(why));
    let script = scripts.first().cloned();
    let script = script.ok_or_else(|| wrong("say which script has the scene, with --script"));
    let command = match command.as_deref() {
        None => Command::Help,
        Some("check") => Command::Check {
            replay: file("say which replay to check")?,
            script: script?,
        },
        Some("branch") => {
            let replay = file("say which replay to branch")?;
            let tick = tick.ok_or_else(|| wrong("say where it branches, such as @120"))?;
            if scene.is_none() && steps.is_none() {
                return Err(wrong("say what changes, with --scene or --steps"));
            }
            Command::Branch(Branch {
                replay,
                tick,
                script: script?,
                scene,
                steps,
                out,
            })
        }
        Some("diff") => {
            let why = "say which two replays to compare";
            Command::Diff {
                replays: [file(why)?, file(why)?],
                scripts,
            }
        }
        Some("why") => Command::Why {
            replay: file("say which replay to ask")?,
            path: value_path
                .ok_or_else(|| wrong("say which value to explain, such as hero.Health"))?,
            tick: tick.ok_or_else(|| wrong("say at which tick, such as @120"))?,
            script: script?,
            changes: changes.unwrap_or(CHANGES),
        },
        Some(other) => return Err(wrong(format!("there is no command `{other}`"))),
    };
    Ok((command, format))
}

fn parse_tick(text: &str) -> Result<u64, Failure> {
    let number = text.strip_prefix('@').and_then(|tick| tick.parse().ok());
    number.ok_or_else(|| wrong(format!("`{text}` is no tick: write it as @120")))
}

/// What a command found out, for people and for programs.
struct Answer {
    code: u8,
    lines: Vec<String>,
    json: serde_json::Value,
}

fn answer((command, format): (Command, Format)) -> Result<u8, Failure> {
    let answer = match command {
        Command::Help => {
            println!("{USAGE}");
            return Ok(DONE);
        }
        Command::Check { replay, script } => check(&replay, &script)?,
        Command::Branch(options) => branch(&options)?,
        Command::Diff { replays, scripts } => diff(&replays, &scripts)?,
        Command::Why {
            replay,
            path,
            tick,
            script,
            changes,
        } => explain(&replay, &path, tick, &script, changes)?,
    };
    let text = match format {
        Format::Json => answer.json.to_string(),
        Format::Text => answer.lines.join("\n"),
    };
    show::print(format, &text).map_err(|e| Failure(FAILED, e.to_string()))?;
    Ok(answer.code)
}

/// Something is wrong with this replay, not with the arguments.
fn failed(replay: &Path, why: impl ToString) -> Failure {
    Failure(FAILED, format!("{}: {}", replay.display(), why.to_string()))
}

fn read(path: &Path) -> Result<Replay<Input>, Failure> {
    let bytes = fs::read(path).map_err(|e| failed(path, e))?;
    Replay::from_bytes(&bytes).map_err(|e| failed(path, e))
}

/// Refuses a replay that wasn't recorded with this script's scene and this build.
fn fits(path: &Path, replay: &Replay<Input>, script: &Script) -> Result<(), Failure> {
    let fits = replay.fits(&script.header()?);
    fits.map_err(|e| failed(path, e))
}

fn hex(number: u64) -> String {
    format!("{number:016x}")
}

/// Where a branch comes from, as JSON. `null` if the run began at tick 0.
fn origin(replay: &Replay<Input>) -> serde_json::Value {
    replay.origin.as_ref().map_or(json!(null), |origin| {
        json!({
            "run": hex(origin.run),
            "tick": origin.tick,
            "content": hex(origin.header.content),
        })
    })
}

fn check(path: &Path, script: &Path) -> Result<Answer, Failure> {
    let script = Script::read(script)?;
    let replay = read(path)?;
    fits(path, &replay, &script)?;
    let seed = replay.header.seed;
    let game = script.start(seed)?;
    let fresh = || script.start(seed).expect("the scene started once");
    play(&replay, game, fresh).map_err(|e| failed(path, e))?;
    let (ticks, snapshots) = (replay.ticks(), replay.snapshots.len());
    let mut lines = vec![format!(
        "the run is the same: {ticks} ticks, {snapshots} snapshots"
    )];
    if let Some(origin) = &replay.origin {
        lines.push(format!(
            "it goes on from tick {} of run {:016x}",
            origin.tick, origin.run
        ));
    }
    Ok(Answer {
        code: DONE,
        lines,
        json: json!({
            "same": true,
            "ticks": [replay.first(), replay.last()],
            "snapshots": snapshots,
            "origin": origin(&replay),
        }),
    })
}

fn branch(options: &Branch) -> Result<Answer, Failure> {
    let Branch { replay: path, .. } = options;
    let script = Script::read(&options.script)?;
    let steps: Option<Vec<Step>> = options.steps.as_deref().map(read_json).transpose()?;
    let replay = read(path)?;
    fits(path, &replay, &script)?;
    let changed = options.scene.as_deref().map(Script::read).transpose()?;
    let next = changed.as_ref().unwrap_or(&script);
    next.scene.can_follow(&script.scene).map_err(wrong)?;

    let out = options.out.clone().unwrap_or_else(|| {
        let mut name = path.file_stem().unwrap_or_default().to_owned();
        name.push(format!("@{}.replay", options.tick));
        path.with_file_name(name)
    });
    may_replace(&out)?;
    // Two names can lead to one file, also by a hard link. Its content tells for all of them.
    if out.is_file() && fs::read(&out).ok() == fs::read(path).ok() {
        return Err(wrong(format!(
            "{}: this is the replay to branch, so it is kept. Name another one with --out <file>",
            out.display()
        )));
    }

    let seed = replay.header.seed;
    let fork = Fork::new(&replay, script.start(seed)?, options.tick).map_err(|e| match e {
        Diverged::NoTick { .. } => wrong(e),
        e => failed(path, e),
    })?;
    let header = Header {
        seed,
        ..next.header()?
    };
    let mut recorder = fork
        .start(next.start(seed)?, header, EVERY)
        .map_err(wrong)?;
    let lines = match &steps {
        Some(steps) => run_steps(&mut recorder, steps)?,
        None => {
            recorder.follow(&replay).map_err(wrong)?;
            vec![]
        }
    };
    let played = Played::end(recorder, lines)?;
    write(&out, &played.replay)?;

    let (first, last) = (played.replay.first(), played.replay.last());
    let mut lines: Vec<String> = played.lines.iter().map(ToString::to_string).collect();
    let content = if header.content == replay.header.content {
        "the same content"
    } else {
        "other content"
    };
    lines.push(format!(
        "recorded ticks {first} to {last} in {}, with {content}",
        out.display()
    ));
    Ok(Answer {
        code: if played.wrong == 0 { DONE } else { FAILED },
        lines,
        json: json!({
            "replay": out.to_string_lossy(),
            "ticks": [first, last],
            "content": hex(header.content),
            "origin": origin(&played.replay),
            "printed": played.lines,
        }),
    })
}

fn diff(paths: &[PathBuf; 2], scripts: &[PathBuf]) -> Result<Answer, Failure> {
    let (a, b) = (read(&paths[0])?, read(&paths[1])?);
    let scripts: Vec<Script> = scripts
        .iter()
        .map(|path| Script::read(path))
        .collect::<Result<_, _>>()?;
    // Before anything is said about the states, also if they turn out to be the same.
    if let Some(first) = scripts.first() {
        fits(&paths[0], &a, first)?;
        let second = scripts.get(1).unwrap_or(first);
        fits(&paths[1], &b, second).map_err(|Failure(code, why)| match scripts.len() {
            1 => Failure(code, format!("{why}, by a second --script")),
            _ => Failure(code, why),
        })?;
    }

    let mut lines = vec![];
    let mut header = vec![];
    for (what, a, b) in [
        ("build", a.header.build, b.header.build),
        ("content", a.header.content, b.header.content),
        ("scripts", a.header.scripts, b.header.scripts),
        ("seed", a.header.seed, b.header.seed),
    ] {
        if a != b {
            let (a, b) = (hex(a), hex(b));
            lines.push(format!("different {what}: {a} in a, {b} in b"));
            header.push(json!({ "what": what, "a": a, "b": b }));
        }
    }
    let ids = [a.id().map_err(wrong)?, b.id().map_err(wrong)?];
    let leaves = |run: &Replay<Input>, id| run.origin.as_ref().is_some_and(|o| o.run == id);
    if leaves(&b, ids[0]) {
        lines.push(format!("b goes on from tick {} of a", b.first()));
    }
    if leaves(&a, ids[1]) {
        lines.push(format!("a goes on from tick {} of b", a.first()));
    }
    let ends = format!(
        "a has ticks {} to {}, b has ticks {} to {}",
        a.first(),
        a.last(),
        b.first(),
        b.last()
    );

    let shared = compare(&a, &b);
    let differs = shared.and_then(|shared| shared.differs);
    match shared {
        None => lines.push(format!("no tick in common: {ends}")),
        Some(shared) => {
            match differs {
                None => lines.push(format!(
                    "the same states from tick {} to {}",
                    shared.first, shared.last
                )),
                Some(tick) if tick == shared.first => lines.push(format!(
                    "first difference at tick {tick}, the first one that both have"
                )),
                Some(tick) => lines.push(format!("first difference at tick {tick}")),
            }
            if a.last() != b.last() {
                lines.push(ends);
            }
        }
    }

    let mut inputs = json!(null);
    let mut found = None;
    if let Some(tick) = differs {
        // What a run had at the tick where the other one left it is in both states.
        let own = |run: &Replay<Input>, id, other: &Replay<Input>| -> Vec<Input> {
            let is_in_both = leaves(other, id) && other.first() == tick;
            let inputs = run.inputs_at(tick).filter(|_| !is_in_both);
            inputs.cloned().collect()
        };
        let (of_a, of_b) = (own(&a, ids[0], &b), own(&b, ids[1], &a));
        if of_a != of_b {
            for (name, inputs) in [("a", &of_a), ("b", &of_b)] {
                for input in inputs {
                    lines.push(format!("input in {name}: {}", json!(input)));
                }
            }
            inputs = json!({ "a": of_a, "b": of_b });
        }
        if let Some(first) = scripts.first() {
            let second = scripts.get(1).unwrap_or(first);
            let a = at(&paths[0], &a, first, tick)?;
            let b = at(&paths[1], &b, second, tick)?;
            let differences = differences(&a, &b).map_err(|e| Failure(FAILED, e.to_string()))?;
            describe(&differences, &mut lines);
            found = Some(differences);
        } else {
            lines.push("give the scene with --script to see what differs".into());
        }
    }
    let same = shared.is_some() && differs.is_none() && a.last() == b.last();
    Ok(Answer {
        code: if same { DONE } else { FAILED },
        lines,
        json: json!({
            "same": same,
            "header": header,
            "a": { "run": hex(ids[0]), "ticks": [a.first(), a.last()], "origin": origin(&a) },
            "b": { "run": hex(ids[1]), "ticks": [b.first(), b.last()], "origin": origin(&b) },
            "shared": shared.map(|s| json!({ "first": s.first, "last": s.last, "differs": s.differs })),
            "inputs": inputs,
            "state": found.as_ref().map(state),
        }),
    })
}

fn explain(
    path: &Path,
    value: &str,
    tick: u64,
    script: &Path,
    changes: usize,
) -> Result<Answer, Failure> {
    let script = Script::read(script)?;
    let replay = read(path)?;
    fits(path, &replay, &script)?;
    let seed = replay.header.seed;
    script.start(seed)?;
    let fresh = || script.start(seed).expect("the scene started once");
    let why = why(&replay, fresh, value, tick, changes).map_err(|e| match e {
        Unexplained::Path(_) | Unexplained::Diverged(Diverged::NoTick { .. }) => wrong(e),
        Unexplained::Diverged(_) => failed(path, e),
    })?;
    let mut lines = vec![why.to_string()];
    if let Some(origin) = &replay.origin {
        lines.push(format!(
            "the replay begins at tick {}: ask run {:016x} for what came before",
            origin.tick, origin.run
        ));
    }
    let mut json = reasons(&why);
    json["origin"] = origin(&replay);
    Ok(Answer {
        code: DONE,
        lines,
        json,
    })
}

/// A number, or text if it is infinite: JSON has no number for that.
fn number(value: f64) -> serde_json::Value {
    match Value::from(value) {
        Value::Number(number) => json!(number),
        Value::Text(text) => json!(text),
    }
}

fn reasons(why: &Why<Input>) -> serde_json::Value {
    let changes = why.changes.iter().map(|change| {
        let parts = change.parts.iter().map(|(operation, value)| {
            json!({ "operation": Operation::from(*operation), "value": value })
        });
        json!({
            "tick": change.tick,
            "from": change.from,
            "clampedFirst": change.clamped_first.as_ref().map(clamp),
            "parts": parts.collect::<Vec<_>>(),
            "clamped": change.clamped.as_ref().map(clamp),
            "to": change.to,
            "by": applied(&change.by),
        })
    });
    let modifiers = why.modifiers.iter().map(|modifier| {
        json!({
            "operation": Operation::from(modifier.operation),
            "value": modifier.value,
            "channel": modifier.channel,
            "counts": modifier.to.is_some(),
            "to": modifier.to.map(number),
            "by": applied(&modifier.by),
        })
    });
    json!({
        "entity": why.entity,
        "attribute": why.attribute,
        "tick": why.tick,
        "value": number(why.value),
        "base": {
            "since": why.since,
            "start": why.start,
            "earlier": why.earlier,
            "changes": changes.collect::<Vec<_>>(),
            "idle": why.idle,
            "value": why.base,
        },
        "modifiers": modifiers.collect::<Vec<_>>(),
        "clamped": why.clamped.as_ref().map(clamp),
    })
}

fn clamp(clamp: &Clamp) -> serde_json::Value {
    let side = match clamp.side {
        Side::Min => "min",
        Side::Max => "max",
    };
    json!({ "bound": side, "to": number(clamp.to), "attribute": clamp.by })
}

fn applied(applied: &Applied<Input>) -> serde_json::Value {
    let (cause, input) = match &applied.cause {
        Cause::Input(input) => ("input", Some(input)),
        Cause::Game => ("game", None),
        Cause::Before => ("before", None),
    };
    json!({
        "effect": applied.effect,
        "level": applied.level,
        "tick": applied.tick,
        "after": applied.after,
        "cast": applied.cast.as_ref().map(|cast| json!({
            "ability": cast.ability,
            "owner": cast.owner,
            "tick": cast.tick,
        })),
        "cause": cause,
        "input": input,
    })
}

/// The game of a replay at a tick.
fn at(path: &Path, replay: &Replay<Input>, script: &Script, tick: u64) -> Result<Ugas, Failure> {
    let game = script.start(replay.header.seed)?;
    seek(replay, game, tick).map_err(|e| failed(path, e))
}

fn state(differences: &Differences) -> serde_json::Value {
    let value = |value: &Option<Value>| match value {
        None => json!(null),
        Some(Value::Number(number)) => json!(number),
        Some(Value::Text(text)) => json!(text),
    };
    let values = differences.values.iter().map(|found| {
        let (entity, name, kind) = match &found.place {
            Place::Global(name) => (None, Some(name), "global"),
            Place::Of { entity, what } => match what {
                Reading::Attribute { name, base: false } => (Some(entity), Some(name), "current"),
                Reading::Attribute { name, base: true } => (Some(entity), Some(name), "base"),
                Reading::Effects => (Some(entity), None, "effects"),
            },
        };
        json!({
            "entity": entity,
            "name": name,
            "kind": kind,
            "a": value(&found.a),
            "b": value(&found.b),
        })
    });
    json!({ "parts": differences.parts, "values": values.collect::<Vec<_>>() })
}

fn describe(differences: &Differences, lines: &mut Vec<String>) {
    lines.push(format!("different parts: {}", differences.parts.join(", ")));
    let show = |value: &Option<Value>| match value {
        None => "not there".to_owned(),
        Some(value) => match value.to_string() {
            // In brackets, because an effect can have the name `nothing`.
            text if text.is_empty() => "(nothing)".to_owned(),
            text => text,
        },
    };
    for found in &differences.values {
        let (a, b) = (show(&found.a), show(&found.b));
        lines.push(format!("{}: {a} in a, {b} in b", found.place));
    }
    if differences.values.is_empty() {
        lines.push("no attribute or active effect differs".into());
    }
}
