//! `kepler-editor` shows a recorded run: any tick, and the values of anybody. `--help` says how.
//!
//! It only reads. It runs its own copy of the simulation, and nothing here changes a tick. With
//! `--hub` it is also a session of the project's hub, and a change there is an edit of the hub.

mod arena;
mod draw;
mod editor;
mod hub;
mod orbit;
mod painter;
mod picture;
mod scene;
mod scrubber;
mod show;
mod window;

use kepler_hub::{Access, Remote};
use kepler_protocol::hub::Role;
use std::{path::PathBuf, process::ExitCode};

type Failure = Box<dyn std::error::Error>;

const USED_WRONG: u8 = 2;
const MOST_TICKS: u64 = 36_000;

const USAGE: &str = "usage: kepler-editor [<replay>] [options]

It opens a replay of arena, such as `kepler-player --replay` writes. Without one, it records a pile
that falls.

  --documents <folder>  what the replay was recorded with, if not with the documents that this program
                        was built with

  --bodies <n>          how many bodies fall, 300 by default and at most 2000
  --ticks <n>           how long the run is, 600 by default and at most 36000
  --memory <MB>         for snapshots, 256 by default. Less makes jumps slower
  --theme <light|dark>  instead of the one of the system
  --frames <n>          plays this many ticks without a window, and says how long they and jumps took
  --screenshot <file>   writes the last of these frames as a PNG
  --select <n>          selects this row of the list, from 0

  --hub <project>       joins the hub of this project: its sessions, news and documents
  --remote <host:port>  joins a hub on another machine, with the token in the file $KEPLER_TOKEN_FILE.
                        $KEPLER_HUB_FINGERPRINT is the only certificate to trust, if you set it
  --as <agent>          who you are in the hub, if not $KEPLER_AGENT
  --role <role>         author by default, or reviewer, coordinator or player

In the window:
  Space           play and pause
  Left, Right     one tick back and forward
  Home, End       first and last tick
  C               put the camera back
  Click a body to see its values. Drag to turn the camera, scroll or pinch to zoom.";

#[derive(Debug, PartialEq)]
struct Options {
    replay: Option<PathBuf>,
    documents: Option<PathBuf>,
    bodies: Option<u16>,
    ticks: Option<u64>,
    memory: usize,
    theme: Option<egui::Theme>,
    frames: Option<u64>,
    screenshot: Option<PathBuf>,
    select: Option<usize>,
    hub: Option<PathBuf>,
    remote: Option<String>,
    agent: Option<String>,
    role: Role,
}

/// `None` for `--help`.
fn options(mut args: lexopt::Parser) -> Result<Option<Options>, lexopt::Error> {
    use lexopt::prelude::{Long, Short, Value, ValueExt};
    let mut options = Options {
        replay: None,
        documents: None,
        bodies: None,
        ticks: None,
        memory: 256,
        theme: None,
        frames: None,
        screenshot: None,
        select: None,
        hub: None,
        remote: None,
        agent: None,
        role: Role::Author,
    };
    while let Some(arg) = args.next()? {
        match arg {
            Value(file) if options.replay.is_none() => options.replay = Some(file.into()),
            Long("documents") => options.documents = Some(args.value()?.into()),
            Long("bodies") => options.bodies = Some(args.value()?.parse()?),
            Long("ticks") => options.ticks = Some(args.value()?.parse()?),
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
            Long("hub") => options.hub = Some(args.value()?.into()),
            Long("remote") => options.remote = Some(args.value()?.string()?),
            Long("as") => options.agent = Some(args.value()?.string()?),
            Long("role") => {
                let role = args.value()?.string()?;
                options.role = serde_json::from_value(serde_json::Value::String(role))
                    .map_err(|_| "--role is author, reviewer, coordinator or player")?;
            }
            Long("help") | Short('h') => return Ok(None),
            _ => return Err(arg.unexpected()),
        }
    }
    if options.replay.is_some() && (options.bodies.is_some() || options.ticks.is_some()) {
        return Err("--bodies and --ticks are for a pile, and not for a replay".into());
    }
    if options.documents.is_some() && options.replay.is_none() {
        return Err("--documents needs a replay".into());
    }
    if options.bodies > Some(scene::MOST_BODIES) {
        return Err("--bodies can be at most 2000".into());
    }
    if options
        .ticks
        .is_some_and(|n| !(1..=MOST_TICKS).contains(&n))
    {
        return Err("--ticks is from 1 to 36000".into());
    }
    if options.frames == Some(0) {
        return Err("--frames needs at least 1".into());
    }
    if options.frames.is_none() && (options.screenshot.is_some() || options.select.is_some()) {
        return Err("--screenshot and --select need --frames".into());
    }
    if options.hub.is_some() && options.remote.is_some() {
        return Err("--hub and --remote are two different hubs".into());
    }
    if options.hub.is_none() && options.remote.is_none() && options.agent.is_some() {
        return Err("--as needs --hub or --remote".into());
    }
    Ok(Some(options))
}

fn run(options: &Options) -> Result<(), Failure> {
    let limit = options.memory.saturating_mul(1_000_000);
    if let Some(replay) = &options.replay {
        let run = arena::open(replay, options.documents.as_deref(), limit)?;
        return show(run, options);
    }
    let (bodies, ticks) = (options.bodies.unwrap_or(300), options.ticks.unwrap_or(600));
    show(scene::record(bodies, ticks, limit)?, options)
}

fn show<G: show::Show>(run: scrubber::Scrubber<G>, options: &Options) -> Result<(), Failure> {
    let mut editor = editor::Editor::new(run);
    if options.hub.is_some() || options.remote.is_some() {
        let agent = options
            .agent
            .clone()
            .or_else(|| std::env::var("KEPLER_AGENT").ok());
        let agent = agent.ok_or("who are you in the hub? Use --as or KEPLER_AGENT")?;
        let access = match &options.hub {
            Some(project) => Access::Here(project.clone()),
            None => {
                let remote = Remote {
                    hub: options.remote.clone(),
                    ..Remote::default()
                };
                Access::find(|| Err("no hub".into()), remote.or_environment())?
            }
        };
        let link = hub::Link::open(&access, &agent, options.role)?;
        editor = editor.with_hub(hub::Connection::start(link));
    }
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
        let replay = parse(&["a.replay", "--documents", "b"]).unwrap().unwrap();
        assert_eq!(replay.replay, Some("a.replay".into()));
        assert_eq!(replay.documents, Some("b".into()));
        for bad in [
            &["--screenshot", "a.png"][..],
            &["--select", "1"],
            &["--frames", "0"],
            &["--ticks", "0"],
            &["--ticks", "36001"],
            &["--bodies", "2001"],
            &["--theme", "pink"],
            &["a.replay", "b.replay"],
            &["a.replay", "--bodies", "5"],
            &["a.replay", "--ticks", "5"],
            &["--documents", "a"],
            &["--as", "ada"],
            &["--hub", "p", "--role", "boss"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
