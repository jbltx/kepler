//! `kepler play --script`: runs the steps of a script on a UGAS scene or on a project, and records a
//! replay.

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

use crate::{
    games::{self, Start},
    live,
};

const USAGE: &str = "usage: kepler play <project>
       kepler play <project> --script <file> [--out <file>]
       kepler play --script <file> [--game <name>] [--out <file>]
       kepler play <project> --hub [--out <file>] [--ticks <n>] [--page <folder>] [--bind <address>]
                   [--port <n>] [--listen <address> --cert <file> --key <file> [--shared-address]]
       kepler play <project> --join <url> --cert-hash <hash> [--hashes <file>]

Runs the steps of a script and records them.

  <project>      a project folder, with its project.toml: the runtime runs its documents and
                 the systems of its blocks. The script is a playtest: `set` gives input actions
                 of a player their values until a later `set`, such as
                 {\"set\": {\"Push\": 1}, \"player\": 0}; `advance` takes seconds; `observe`
                 prints the tick and the state hash; `expect` names an instance and the values of
                 its attributes, the tags it has and those it hasn't, such as
                 {\"expect\": \"crate\", \"attributes\": {\"Health\": 100}, \"without\": [\"State.Dead\"]}.
                 Player 0 sits at the start, any other when a step first sets their actions,
                 as a server seats people who join: in the first role with a seat left.
                 `kepler replay check <replay> --project <project>` checks it.
                 Without --script, it plays each JSON file of the project's playtests/ folder
                 and writes no replay

Without a project, a script is JSON:

  {\"seed\": 7,
   \"scene\": {\"effects\": [...], \"controllers\": [...],
             \"entities\": [{\"name\": \"crate\", \"controller\": \"GC_Crate\"}]},
   \"steps\": [{\"set\": {\"apply\": {\"effect\": \"GE_Wear\", \"to\": \"crate\"}}},
             {\"advance\": 60},
             {\"observe\": \"crate.Health\", \"expect\": 95}]}

  set        gives the scene an input: `apply` as above, or `cast`, such as
             {\"cast\": {\"ability\": \"GA_Lift\", \"by\": \"robot\", \"at\": \"crate\"}}
  advance    runs that many ticks, 60 a second
  observe    prints a value: <entity>.<attribute>, or <entity>.<attribute>.base.
             With `expect`, a different value fails. If names with dots make it mean two values,
             it is refused

A controller lists its abilities, and the scene has them, such as

  \"abilities\": [{\"name\": \"GA_Lift\", \"cost\": \"GE_Cost\", \"cooldown\": \"GE_Cooldown\",
                 \"tasks\": [{\"wait\": 0.5}, {\"apply_to_target\": \"GE_Damage\"}]}]

A cost is an instant effect. A cooldown grants a tag below `Cooldown`.

  --game <name>  the game of a script without a project: scene, if you don't say
  --out <file>   where the replay goes. Otherwise next to the script, as <script>.replay.
                 An older replay there is replaced. Any other file with something in it is kept,
                 also the script itself: then nothing runs

  --hub          runs the project in real time, hosts its hub and serves the web player. People on
                 the page and hub sessions with the role `player` take seats of the project's roles,
                 and send the actions of their role. A session drives a role by its name:
                 {\"type\": \"drive\", \"game\": <the project's name>, \"character\": <role>}. Ctrl+C
                 ends the run and writes its replay, live.replay without --out
  --ticks <n>    ends the run after so many ticks
  --page <folder>
                 the built web player, target/player-web if you don't say
  --bind <address>, --port <n>
                 where the page is: 127.0.0.1 and 8114 if you don't say
  --listen <address>, --cert <file>, --key <file>, --shared-address
                 lets agents of other machines into the hub, as in `kepler hub serve`

  --join <url>   plays a run of `kepler serve-game <project>` for an agent, as a player on the
                 wire, with lines of JSON: each line on stdin is a request, and gets one line on
                 stdout. The agent takes a seat of the project's roles. {\"type\": \"sense\"}
                 gives its player, its role, the actions it may send and the entities its role
                 controls, in the newest snapshot. {\"type\": \"act\", \"action\": …} sends the
                 values of the project's actions, such as {\"Push\": 1}, for a tick soon, and
                 gives the tick. The end of stdin leaves the run
  --cert-hash <hash>
                 the certificate's SHA-256 that `kepler serve-game` prints
  --hashes <file>
                 writes the tick and state hash of each snapshot there when it leaves, for
                 `kepler replay check --hashes`

Exit codes:
  0  done
  1  a value wasn't the expected one. The replay is written, if one was asked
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
        Some(Command::Script(options)) => {
            (games::find(&options.game).map_err(wrong)?.play)(&options)
        }
        Some(Command::Live(options)) => live::run(*options),
        Some(Command::Playtests(project)) => crate::project::playtests(&project),
        Some(Command::Join(options)) => crate::join::run(&options),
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

enum Command {
    Join(crate::join::Options),
    /// Each playtest of the project in this folder.
    Playtests(PathBuf),
    Script(Options),
    Live(Box<live::Options>),
}

fn parse(args: &mut Parser) -> Result<Option<Command>, Failure> {
    let (mut project, mut game) = (None, None);
    let (mut script, mut out) = (None, None);
    let (mut join, mut cert_hash, mut hashes) = (None, None, None);
    let (mut live, mut hub, mut only_live) = (live::Options::default(), false, None);
    let (mut listen, mut cert, mut key) = (None, None, None);
    while let Some(arg) = args.next()? {
        if let Arg::Long(
            name @ ("bind" | "port" | "page" | "ticks" | "listen" | "cert" | "key"
            | "shared-address"),
        ) = arg
        {
            only_live = Some(name.to_owned());
        }
        match arg {
            Arg::Long("help") | Arg::Short('h') => return Ok(None),
            Arg::Long("script") => script = Some(PathBuf::from(args.value()?)),
            Arg::Long("game") => game = Some(args.value()?.string()?),
            Arg::Value(folder) if project.is_none() => project = Some(PathBuf::from(folder)),
            Arg::Long("out") => out = Some(PathBuf::from(args.value()?)),
            Arg::Long("join") => join = Some(args.value()?.string()?),
            Arg::Long("cert-hash") => cert_hash = Some(args.value()?.string()?),
            Arg::Long("hashes") => hashes = Some(PathBuf::from(args.value()?)),
            Arg::Long("hub") => hub = true,
            Arg::Long("bind") => live.bind = args.value()?.parse()?,
            Arg::Long("port") => live.port = args.value()?.parse()?,
            Arg::Long("page") => live.page = Some(PathBuf::from(args.value()?)),
            Arg::Long("ticks") => live.ticks = Some(args.value()?.parse()?),
            Arg::Long("listen") => listen = Some(args.value()?.parse()?),
            Arg::Long("cert") => cert = Some(PathBuf::from(args.value()?)),
            Arg::Long("key") => key = Some(PathBuf::from(args.value()?)),
            Arg::Long("shared-address") => live.shared_address = true,
            other => return Err(other.unexpected().into()),
        }
    }
    if let Some(name) = &only_live
        && !hub
    {
        return Err(wrong(format!("--{name} belongs to a live run: add --hub")));
    }
    if let Some(folder) = &project
        && !crate::project::is_project(folder)
    {
        return Err(wrong(format!(
            "{} has no project.toml, so it isn't a project",
            folder.display()
        )));
    }
    if hub && join.is_none() {
        live.project = project.ok_or_else(|| wrong("--hub runs a project: name its folder"))?;
        if let Some(out) = out {
            live.out = out;
        }
        if script.is_some() || game.is_some() || cert_hash.is_some() || hashes.is_some() {
            return Err(wrong(
                "people and agents play a live run: leave out --script, --game, --cert-hash and \
                 --hashes",
            ));
        }
        let live = live_run(live, (listen, cert, key))?;
        return Ok(Some(Command::Live(Box::new(live))));
    }
    if let Some(url) = join {
        if script.is_some() || out.is_some() || game.is_some() || hub || only_live.is_some() {
            return Err(wrong(
                "--join plays a run of `kepler serve-game`: it takes only a project, \
                 --cert-hash and --hashes",
            ));
        }
        let project = project.ok_or_else(|| {
            wrong("--join plays a run of `kepler serve-game <project>`: name the project")
        })?;
        let hash = cert_hash.ok_or_else(|| wrong("--join needs the server's --cert-hash"))?;
        return Ok(Some(Command::Join(crate::join::Options {
            url,
            hash: crate::join::parse_hash(&hash)?,
            hashes,
            project,
        })));
    }
    if cert_hash.is_some() {
        return Err(wrong("--cert-hash belongs to --join"));
    }
    if hashes.is_some() {
        return Err(wrong("--hashes belongs to --join"));
    }
    let script = match (script, &project, &game) {
        (Some(script), ..) => script,
        (None, Some(_), Some(_)) => {
            return Err(wrong("the runtime plays a project: leave out --game"));
        }
        (None, Some(project), None) if out.is_none() => {
            return Ok(Some(Command::Playtests(project.clone())));
        }
        (None, Some(_), None) => {
            return Err(wrong(
                "a project's playtests write no replay: leave out --out, or name one with \
                 --script <file>",
            ));
        }
        (None, None, _) => {
            return Err(wrong("say which script to play with --script <file>"));
        }
    };
    // A project folder: the runtime runs it. Without one, the script brings its UGAS scene.
    let game = match (&project, game) {
        (Some(_), Some(_)) => {
            return Err(wrong("the runtime plays a project: leave out --game"));
        }
        (Some(_), None) => crate::project::Run::NAME.to_owned(),
        (None, game) => game.unwrap_or_else(|| Ugas::NAME.to_owned()),
    };
    Ok(Some(Command::Script(Options {
        game,
        script,
        documents: project,
        out,
    })))
}

/// The live run, with the address where agents of other machines reach its hub.
fn live_run(
    mut live: live::Options,
    (listen, cert, key): (
        Option<std::net::SocketAddr>,
        Option<PathBuf>,
        Option<PathBuf>,
    ),
) -> Result<live::Options, Failure> {
    live.others = match (listen, cert, key) {
        (None, None, None) => None,
        (Some(address), Some(certificate), Some(key)) => Some(kepler_hub::Others {
            address,
            certificate,
            key,
        }),
        _ => {
            let why = "other machines need TLS. Use --listen, --cert and --key together";
            return Err(wrong(why));
        }
    };
    if live.shared_address && live.others.is_none() {
        return Err(wrong(
            "--shared-address is about other machines. Use it with --listen",
        ));
    }
    Ok(live)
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
    /// An `observe` of a playtest, with the state hash there.
    Label { tick: u64, label: String, hash: u64 },
    /// What an `expect` of a playtest wanted and didn't get, such as `Health of crate is 50,
    /// expected 100`.
    Unmet {
        file: String,
        tick: u64,
        step: usize,
        why: String,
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
            Self::Label { tick, label, hash } => write!(f, "@{tick} {label} {hash:016x}"),
            Self::Unmet {
                file,
                tick,
                step,
                why,
            } => write!(f, "{file}: step {step}, tick {tick}: {why}"),
        }
    }
}

/// A script that ran.
pub struct Played<I> {
    pub replay: Replay<I>,
    /// What it printed.
    pub lines: Vec<Line>,
    /// How many values weren't the expected ones, and expectations that didn't hold.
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
                } | Line::Unmet { .. }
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

/// [`held`] for a path such as `crate.Health`. `None` for a Base Value: the engine keeps no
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
fn held(view: &View, attribute: &str, expected: f64) -> Option<String> {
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

    fn command(args: &[&str]) -> Result<Option<Command>, Failure> {
        super::parse(&mut Parser::from_args(args.iter().copied()))
    }

    fn refused(args: &[&str]) -> String {
        match command(args) {
            Err(Failure(USED_WRONG, why)) => why,
            Err(Failure(_, why)) => panic!("{why}"),
            Ok(_) => panic!("{args:?} ran"),
        }
    }

    const STILL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/projects/still");

    #[test]
    fn join_takes_a_project_and_its_own_options() {
        let hash = "ab".repeat(32);
        let url = "https://127.0.0.1:4433";
        let Ok(Some(Command::Join(join))) = command(&[
            STILL,
            "--join",
            url,
            "--cert-hash",
            &hash,
            "--hashes",
            "a.hashes",
        ]) else {
            panic!("--join is refused");
        };
        assert_eq!(
            join,
            crate::join::Options {
                url: url.into(),
                hash: [0xab; 32],
                hashes: Some(PathBuf::from("a.hashes")),
                project: PathBuf::from(STILL),
            }
        );
        let alone = refused(&["--join", url, "--cert-hash", &hash]);
        assert!(alone.contains("name the project"), "{alone}");
        assert!(refused(&[STILL, "--join", url]).contains("--cert-hash"));
        assert!(refused(&[STILL, "--join", url, "--cert-hash", "ab"]).contains("64 hex digits"));
        let scripted = refused(&[STILL, "--join", url, "--cert-hash", &hash, "--script", "s"]);
        assert!(scripted.contains("takes only"), "{scripted}");
        assert!(refused(&["--script", "x", "--cert-hash", "a"]).contains("belongs to --join"));
        assert!(refused(&["--script", "x", "--hashes", "a"]).contains("belongs to --join"));
        // A game's options are gone: each project brings its own documents and roles.
        for gone in ["--as", "--documents"] {
            assert!(
                command(&[STILL, gone, "x", "--script", "s"]).is_err(),
                "{gone}"
            );
        }
    }

    #[test]
    fn a_live_run_takes_a_project_and_its_own_options() {
        let Ok(Some(Command::Live(live))) = command(&[
            STILL,
            "--hub",
            "--port",
            "0",
            "--ticks",
            "60",
            "--out",
            "x",
            "--listen",
            "0.0.0.0:7878",
            "--cert",
            "c",
            "--key",
            "k",
            "--shared-address",
        ]) else {
            panic!("no live run");
        };
        assert_eq!(live.project, PathBuf::from(STILL));
        assert_eq!((live.port, live.ticks), (0, Some(60)));
        assert_eq!(live.out, PathBuf::from("x"));
        assert!(live.others.is_some() && live.shared_address);
        assert!(refused(&["--hub"]).contains("name its folder"));
        let no_project = refused(&[env!("CARGO_MANIFEST_DIR"), "--hub"]);
        assert!(no_project.contains("isn't a project"), "{no_project}");
        assert!(refused(&[STILL, "--hub", "--script", "s.json"]).contains("--script"));
        assert!(refused(&[STILL, "--hub", "--listen", "0.0.0.0:1"]).contains("TLS"));
        assert!(refused(&[STILL, "--hub", "--shared-address"]).contains("--listen"));
        assert!(refused(&["--port", "1", "--script", "s"]).contains("add --hub"));
        let hash = "ab".repeat(32);
        let joined = refused(&[STILL, "--hub", "--join", "u", "--cert-hash", &hash]);
        assert!(joined.contains("takes only"), "{joined}");
    }

    #[test]
    fn a_script_plays_a_project_or_a_scene() {
        // A folder without a project.toml is no project.
        let manifest = env!("CARGO_MANIFEST_DIR");
        let no_project = refused(&[manifest, "--script", "s.json"]);
        assert!(no_project.contains("isn't a project"), "{no_project}");
        let Ok(Some(Command::Script(options))) = command(&[STILL, "--script", "s.json"]) else {
            panic!("a project with a script is refused");
        };
        assert_eq!(options.game, crate::project::Run::NAME);
        assert_eq!(options.documents, Some(PathBuf::from(STILL)));
        let Ok(Some(Command::Script(options))) = command(&["--script", "s.json"]) else {
            panic!("a scene's script is refused");
        };
        assert_eq!(options.game, Ugas::NAME);
        let Ok(Some(Command::Script(options))) = command(&["--game", "x", "--script", "s.json"])
        else {
            panic!("--game is refused");
        };
        assert_eq!(options.game, "x");
        assert!(refused(&[STILL, "--game", "x", "--script", "s"]).contains("leave out --game"));
        // Without a script, each playtest of the project, and no replay.
        let Ok(Some(Command::Playtests(project))) = command(&[STILL]) else {
            panic!("a project alone is refused");
        };
        assert_eq!(project, PathBuf::from(STILL));
        assert!(refused(&[STILL, "--out", "x"]).contains("no replay"));
        assert!(refused(&[STILL, "--game", "x"]).contains("leave out --game"));
        assert!(refused(&[]).contains("--script"));
        assert!(matches!(command(&["--help"]), Ok(None)));
    }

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
            "controllers": [{"name": "GC_Crate", "attributes": [{"name": "Health", "base": 100.0}]}],
            "entities": [{"name": "crate", "controller": "GC_Crate"}]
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
            r#"[{"set": {"apply": {"effect": "GE_Burn", "to": "crate"}}},
                {"observe": "crate.Health", "expect": 100},
                {"advance": 31},
                {"observe": "crate.Health", "expect": 95},
                {"observe": "crate.Health.base", "expect": 90}]"#,
        )
        .play()
        .unwrap();
        assert_eq!(
            lines(&played),
            [
                "@0 crate.Health = 100",
                "@31 crate.Health = 95",
                "@31 crate.Health.base = 95, expected 90"
            ]
        );
        assert_eq!(played.wrong, 1);
        assert_eq!(played.replay.ticks(), 31);
        assert_eq!(played.replay.inputs.len(), 1);
    }

    #[test]
    fn says_which_bound_holds_a_value() {
        let steps = r#"[{"set": {"apply": {"effect": "GE_Boost", "to": "crate"}}},
            {"observe": "crate.Health", "expect": 120},
            {"observe": "crate.Health", "expect": 90},
            {"observe": "crate.Energy", "expect": -30},
            {"observe": "crate.Energy", "expect": 200},
            {"observe": "crate.Health.base", "expect": 120}]"#;
        let attributes = r#"{"name": "Health", "base": 100.0, "max": 100.0},
            {"name": "Energy", "base": 50.0, "min": 0.0}"#;
        let boost = r#""effects": [{"name": "GE_Boost", "duration": {"seconds": 9.0},
            "modifiers": [{"attribute": "Health", "operation": "add", "value": 20.0},
                          {"attribute": "Energy", "operation": "add", "value": -80.0}]},"#;
        let text = BURN
            .replace("STEPS", steps)
            .replace(r#"{"name": "Health", "base": 100.0}"#, attributes)
            .replace(r#""effects": ["#, boost);
        let played = parse(&text).unwrap().play().unwrap();
        assert_eq!(
            lines(&played),
            [
                "@0 crate.Health = 100, expected 120: held at the maximum 100",
                // The bound doesn't keep it from 90.
                "@0 crate.Health = 100, expected 90",
                "@0 crate.Energy = 0, expected -30: held at the minimum 0",
                "@0 crate.Energy = 0, expected 200",
                "@0 crate.Health.base = 100, expected 120"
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
            r#"[{"set": {"apply": {"effect": "GE_Huge", "to": "crate"}}},
                {"set": {"apply": {"effect": "GE_Huge", "to": "crate"}}}]"#,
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
            failure(r#"[{"advance": 1}, {"observe": "crate.Energy"}]"#),
            "step 2: `crate.Energy` is no value: write <entity>.<attribute>, or \
             <entity>.<attribute>.base"
        );
        assert_eq!(
            failure(r#"[{"set": {"apply": {"effect": "GE_Burn", "to": "ada"}}}]"#),
            "step 1: no entity is named `ada`"
        );
        let two = "step 1: a step has one of `set`, `advance` or `observe`, and `expect` only \
                   with `observe`";
        assert_eq!(
            failure(r#"[{"advance": 1, "observe": "crate.Health"}]"#),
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
                "controllers": [{"name": "GC_Crate", "abilities": ["GA_Burn"], "attributes": [
                    {"name": "Health", "base": 100.0, "min": 0.0, "max": 100.0}]}],
                "entities": [{"name": "crate", "controller": "GC_Crate"}]
            },
            "steps": [{"set": {"apply": {"effect": "GE_Burn", "to": "crate", "level": 2}}},
                      {"advance": 1},
                      {"observe": "crate.Health", "expect": 95.0},
                      {"set": {"cast": {"ability": "GA_Burn", "by": "crate", "at": "crate"}}}]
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
            .replace(r#""controller": "GC_Crate""#, r#""controller": "GC_Gone""#);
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
