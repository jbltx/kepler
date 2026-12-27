//! `kepler replay`: what a recorded run can answer.

use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use kepler_replay::ugas::Operation;
use kepler_replay::why::{Applied, Cause, Clamp, Side, Unexplained, Why, why};
use kepler_replay::{
    Differences, Diverged, Fork, Game, Place, Reading, Replay, Value, compare, differences,
    game_of, play, seek,
};
use lexopt::{Arg, Parser, ValueExt};
use serde::Serialize;
use serde_json::json;

use crate::games::{self, InputOf, Start};
use crate::play::{DONE, EVERY, FAILED, Failure, Played, exit, may_replace, write, wrong};
use crate::show::{self, Format};

const USAGE: &str = "usage: kepler replay <command>

  check <replay> <content>
      plays a replay again. Each state hash and snapshot must be as recorded

  branch <replay> @<tick> <content> [--scene <path>] [--steps <file>] [--out <file>]
      goes on from a tick in another way, and records that. The inputs that the run had at the tick
      stay
      --scene <path>   the content to go on with, such as a copy with more damage: a script, or a
                       folder with documents. Entities and base values can't change: they are in the
                       state
      --steps <file>   a JSON array of steps, as in a script. They come instead of the inputs that
                       the run had later. Without it, those come again. In arena no key is down when
                       the steps begin, so the hero stops
      --out <file>     otherwise next to the replay, as <replay>@<tick>.replay. Files are kept as
                       in `kepler play`, and so is the replay itself

  diff <a> <b> [<content>] [<content>]
      finds the first tick whose states differ, and with the content also what differs there. If the
      runs have different content, give both

  why <replay> <entity>.<attribute> @<tick> <content> [--changes <n>]
      explains a value: what changed the base value, what active effects make of it, what holds it
      at a bound, and which input, ability and effect is behind each. A change has the first tick
      that shows it, so what tick 41 did is at tick 42
      --changes <n>   shows the last <n> changes of the base value, 10 without it. The others are
                      counted

<content> is what the run was recorded with. The replay says which game it is of:
  --script <file>        for a scene: the script. Its own steps don't matter
  --documents <folder>   for arena. Not needed for the documents that this program was built with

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

pub enum Command {
    Check {
        replay: PathBuf,
        content: Given,
    },
    Branch(Branch),
    Diff {
        replays: [PathBuf; 2],
        content: Given,
    },
    Why {
        replay: PathBuf,
        path: String,
        tick: u64,
        content: Given,
        changes: usize,
    },
}

/// Files with the content of the runs, each with the option that named it.
type Given = Vec<(&'static str, PathBuf)>;

pub struct Branch {
    replay: PathBuf,
    tick: u64,
    content: Given,
    scene: Option<PathBuf>,
    steps: Option<PathBuf>,
    out: Option<PathBuf>,
}

/// `None` for the help.
fn parse(args: &mut Parser) -> Result<(Option<Command>, Format), Failure> {
    let mut format = Format::Text;
    let (mut command, mut files) = (None, Vec::<PathBuf>::new());
    let (mut tick, mut content) = (None, Given::new());
    let (mut scene, mut steps, mut out) = (None, None, None);
    let (mut value_path, mut changes) = (None, None);
    while let Some(arg) = args.next()? {
        let name = command.as_deref().unwrap_or_default();
        let (branches, diffs, asks) = (name == "branch", name == "diff", name == "why");
        match arg {
            Arg::Long("help") | Arg::Short('h') => return Ok((None, format)),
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
            Arg::Long("script") if content.len() < if diffs { 2 } else { 1 } => {
                content.push(("--script", args.value()?.into()));
            }
            Arg::Long("documents") if content.len() < if diffs { 2 } else { 1 } => {
                content.push(("--documents", args.value()?.into()));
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
    let command = match command.as_deref() {
        None => return Ok((None, format)),
        Some("check") => Command::Check {
            replay: file("say which replay to check")?,
            content,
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
                content,
                scene,
                steps,
                out,
            })
        }
        Some("diff") => {
            let why = "say which two replays to compare";
            Command::Diff {
                replays: [file(why)?, file(why)?],
                content,
            }
        }
        Some("why") => Command::Why {
            replay: file("say which replay to ask")?,
            path: value_path
                .ok_or_else(|| wrong("say which value to explain, such as hero.Health"))?,
            tick: tick.ok_or_else(|| wrong("say at which tick, such as @120"))?,
            content,
            changes: changes.unwrap_or(CHANGES),
        },
        Some(other) => return Err(wrong(format!("there is no command `{other}`"))),
    };
    Ok((Some(command), format))
}

fn parse_tick(text: &str) -> Result<u64, Failure> {
    let number = text.strip_prefix('@').and_then(|tick| tick.parse().ok());
    number.ok_or_else(|| wrong(format!("`{text}` is no tick: write it as @120")))
}

/// What a command found out, for people and for programs.
pub struct Answer {
    code: u8,
    lines: Vec<String>,
    json: serde_json::Value,
}

fn answer((command, format): (Option<Command>, Format)) -> Result<u8, Failure> {
    let Some(command) = command else {
        println!("{USAGE}");
        return Ok(DONE);
    };
    let path = match &command {
        Command::Check { replay, .. } | Command::Why { replay, .. } => replay,
        Command::Branch(options) => &options.replay,
        Command::Diff { replays, .. } => &replays[0],
    };
    let bytes = fs::read(path).map_err(|e| failed(path, e))?;
    let game = game_of(&bytes).map_err(|e| failed(path, e))?;
    let game = games::find(&game).map_err(|e| failed(path, e))?;
    let answer = (game.replay)(&command)?;
    let text = match format {
        Format::Json => answer.json.to_string(),
        Format::Text => answer.lines.join("\n"),
    };
    show::print(format, &text).map_err(|e| Failure(FAILED, e.to_string()))?;
    Ok(answer.code)
}

/// The answer for replays of one game.
pub fn run_on<S: Start>(command: &Command) -> Result<Answer, Failure> {
    match command {
        Command::Check { replay, content } => check::<S>(replay, content),
        Command::Branch(options) => branch::<S>(options),
        Command::Diff { replays, content } => diff::<S>(replays, content),
        Command::Why {
            replay,
            path,
            tick,
            content,
            changes,
        } => explain::<S>(replay, path, *tick, content, *changes),
    }
}

/// Something is wrong with this replay, not with the arguments.
fn failed(replay: &Path, why: impl ToString) -> Failure {
    Failure(FAILED, format!("{}: {}", replay.display(), why.to_string()))
}

fn read<S: Start>(path: &Path) -> Result<Replay<InputOf<S>>, Failure> {
    let bytes = fs::read(path).map_err(|e| failed(path, e))?;
    let game = game_of(&bytes).map_err(|e| failed(path, e))?;
    if game != S::Game::NAME {
        let why = format!("it is of `{game}`, and not of `{}`", S::Game::NAME);
        return Err(failed(path, why));
    }
    Replay::from_bytes(&bytes).map_err(|e| failed(path, e))
}

/// The content that somebody gave, or else what the game brings.
fn contents<S: Start>(given: &Given) -> Result<Vec<S>, Failure> {
    let given = given.iter().map(|(option, path)| {
        if *option != S::OPTION {
            let (game, takes) = (S::Game::NAME, S::OPTION);
            let why = format!("a replay of `{game}` takes {takes}, and not {option}");
            return Err(wrong(why));
        }
        S::read(path)
    });
    let given: Vec<S> = given.collect::<Result<_, _>>()?;
    Ok(if given.is_empty() {
        S::built_in().into_iter().collect()
    } else {
        given
    })
}

/// The content that a replay was recorded with, and the replay. Any other content is refused, and so
/// is another build.
fn open<S: Start>(path: &Path, given: &Given) -> Result<(S, Replay<InputOf<S>>), Failure> {
    let content = contents::<S>(given)?.pop();
    let content = content.ok_or_else(|| wrong("say which script has the scene, with --script"))?;
    let replay = read::<S>(path)?;
    fits(path, &replay, &content).map_err(|Failure(code, why)| {
        Failure(
            code,
            if given.is_empty() {
                format!("{why}, by {}", S::OPTION)
            } else {
                why
            },
        )
    })?;
    Ok((content, replay))
}

fn fits<S: Start>(path: &Path, replay: &Replay<InputOf<S>>, content: &S) -> Result<(), Failure> {
    let fits = replay.fits(&content.header(replay.header.seed)?);
    fits.map_err(|e| failed(path, e))
}

/// The one of `contents` that a replay was recorded with.
fn pick<'c, S: Start>(
    path: &Path,
    replay: &Replay<InputOf<S>>,
    contents: &'c [S],
) -> Result<&'c S, Failure> {
    let mut refused = None;
    for content in contents {
        match fits(path, replay, content) {
            Ok(()) => return Ok(content),
            Err(why) => refused = Some(why),
        }
    }
    Err(refused.unwrap_or_else(|| wrong(format!("give the content with {}", S::OPTION))))
}

fn hex(number: u64) -> String {
    format!("{number:016x}")
}

/// Where a branch comes from, as JSON. `null` if the run began at tick 0.
fn origin<I>(replay: &Replay<I>) -> serde_json::Value {
    replay.origin.as_ref().map_or(json!(null), |origin| {
        json!({
            "run": hex(origin.run),
            "tick": origin.tick,
            "content": hex(origin.header.content),
        })
    })
}

fn check<S: Start>(path: &Path, given: &Given) -> Result<Answer, Failure> {
    let (content, replay) = open::<S>(path, given)?;
    let seed = replay.header.seed;
    let game = content.start(seed)?;
    let fresh = || content.start(seed).expect("the scene started once");
    play(&replay, game, fresh).map_err(|e| failed(path, e))?;
    let (ticks, snapshots) = (replay.ticks(), replay.snapshots.len());
    // Each hash was compared, so the last one stands for the run: another build can show it too.
    // A replay that reads has at least one.
    let hash = format!("{:016x}", replay.hashes.last().copied().unwrap_or_default());
    let mut lines = vec![format!(
        "the run is the same: {ticks} ticks, {snapshots} snapshots, state hash {hash} at the end"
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
            "hash": hash,
            "origin": origin(&replay),
        }),
    })
}

fn branch<S: Start>(options: &Branch) -> Result<Answer, Failure> {
    let Branch { replay: path, .. } = options;
    let (before, replay) = open::<S>(path, &options.content)?;
    let changed = options.scene.as_deref().map(S::read).transpose()?;
    let next = changed.as_ref().unwrap_or(&before);
    next.can_follow(&before)?;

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
    let fork = Fork::new(&replay, before.start(seed)?, options.tick).map_err(|e| match e {
        Diverged::NoTick { .. } => wrong(e),
        e => failed(path, e),
    })?;
    let header = next.header(seed)?;
    let mut recorder = fork
        .start(next.start(seed)?, header, EVERY)
        .map_err(wrong)?;
    let lines = match &options.steps {
        Some(steps) => next.run(&mut recorder, steps)?,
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

fn diff<S: Start>(paths: &[PathBuf; 2], given: &Given) -> Result<Answer, Failure> {
    let (a, b) = (read::<S>(&paths[0])?, read::<S>(&paths[1])?);
    let mut contents = contents::<S>(given)?;
    if !given.is_empty() {
        // So one folder is enough for a run and its branch with changed documents.
        contents.extend(S::built_in());
    }
    // Before anything is said about the states, also if they turn out to be the same.
    let of_a = pick(&paths[0], &a, &contents);
    let of_b = pick(&paths[1], &b, &contents);
    let found = match given.len() {
        // Nobody promised that it fits, and the hashes still tell much.
        0 => of_a.ok().zip(of_b.ok()),
        given => {
            let hint = |Failure(code, why)| match given {
                1 => Failure(code, format!("{why}, by a second {}", S::OPTION)),
                _ => Failure(code, why),
            };
            Some((of_a.map_err(hint)?, of_b.map_err(hint)?))
        }
    };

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
    let leaves = |run: &Replay<InputOf<S>>, id| run.origin.as_ref().is_some_and(|o| o.run == id);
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
    let mut states = None;
    if let Some(tick) = differs {
        // What a run had at the tick where the other one left it is in both states.
        let own = |run: &Replay<_>, id, other: &Replay<_>| -> Vec<serde_json::Value> {
            let is_in_both = leaves(other, id) && other.first() == tick;
            let inputs = run.inputs_at(tick).filter(|_| !is_in_both);
            inputs.map(|input| json!(input)).collect()
        };
        let (of_a, of_b) = (own(&a, ids[0], &b), own(&b, ids[1], &a));
        if of_a != of_b {
            for (name, inputs) in [("a", &of_a), ("b", &of_b)] {
                for input in inputs {
                    lines.push(format!("input in {name}: {input}"));
                }
            }
            inputs = json!({ "a": of_a, "b": of_b });
        }
        if let Some((of_a, of_b)) = found {
            let a = at(&paths[0], &a, of_a, tick)?;
            let b = at(&paths[1], &b, of_b, tick)?;
            let differences = differences(&a, &b).map_err(|e| Failure(FAILED, e.to_string()))?;
            describe(&differences, &mut lines);
            states = Some(differences);
        } else {
            let option = S::OPTION;
            lines.push(format!(
                "give the content with {option} to see what differs"
            ));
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
            "state": states.as_ref().map(state),
        }),
    })
}

fn explain<S: Start>(
    path: &Path,
    value: &str,
    tick: u64,
    given: &Given,
    changes: usize,
) -> Result<Answer, Failure> {
    let (content, replay) = open::<S>(path, given)?;
    let seed = replay.header.seed;
    content.start(seed)?;
    let fresh = || content.start(seed).expect("the scene started once");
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

fn reasons<I: Serialize>(why: &Why<I>) -> serde_json::Value {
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

fn applied<I: Serialize>(applied: &Applied<I>) -> serde_json::Value {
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
        "source": applied.source.as_ref().map(|source| json!({
            "kind": source.kind,
            "name": source.name,
        })),
    })
}

/// The game of a replay at a tick.
fn at<S: Start>(
    path: &Path,
    replay: &Replay<InputOf<S>>,
    content: &S,
    tick: u64,
) -> Result<S::Game, Failure> {
    let game = content.start(replay.header.seed)?;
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
                Reading::Other(what) => (Some(entity), None, *what),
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
