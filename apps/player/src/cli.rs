use crate::{
    Result, bench, figure, file, hashes,
    look::Look,
    marks,
    orbit::Orbit,
    picture,
    player::{Owner, Player},
    scene, script, window,
};
use kepler_render::Gpu;
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

const USED_WRONG: u8 = 2;

/// What the player says when it has nothing to play.
const NEEDS_PROJECT: &str =
    "kepler-player plays a project: give the folder with its project.toml, or see --help";

const USAGE: &str = "usage: kepler-player [options] <project folder>

  <project folder>      plays the project in this folder, the one with its project.toml. Its
                        InputMapping documents bind the keys to the actions of its first role, its
                        screens read its resources by name, and its first camera rig follows. Goes
                        alone, or with --frames, --script, --screenshot, --replay, --preset and
                        --no-post, with --hashes and --script, with --bench, or with --marks. With
                        --join, it joins the server of the project, such as `kepler serve-game
                        <project>`, and the keys send the actions of the role that the server gives.
                        With --relay, it plays peer to peer with others who run the same project

  --bodies <n>          plays a pile of this many bodies instead of a project, at most 10000
  --frames <n>          plays this many ticks without a window, and says how long they took
  --script <file>       presses the keys of a playtest, a JSON file of `kepler_protocol::playtest`
  --screenshot <file>   writes the last of these frames as a PNG
  --replay <file>       writes a replay of the project when the run ends or the window closes.
                        `kepler replay` can check, branch, compare and explain it
  --hashes <n>          prints the state hash of each of this many ticks, and draws nothing. A project
                        plays the keys of --script, or none, and a pile fixed keys
  --marks               with a project folder: plays each clip of each model of its figure map, and
                        prints how far each marker misses its constraint, such as how far a planted
                        foot slides. Fails if one is over its limit. `cargo xtask anim` runs it
  --figure <n>          prints a hash of the skinned test model at each of this many ticks, and
                        draws nothing
  --no-post             draws without post effects
  --preset <name>       with a project folder and --frames: draws with this preset of the project's
                        presets, and its settings menu open
  --bench               with a project folder: measures a frame of the project with each post effect
                        of its look, and fails if one takes longer than its budget
  --join <url>          with a project folder: joins the server that runs it, such as `kepler
                        serve-game`, at an address such as https://127.0.0.1:4433. Needs --cert-hash
  --cert-hash <hash>    the SHA-256 of the server's certificate, which `kepler serve-game` prints
  --hashes <file>       with --join: writes the state hash of each tick restored from the server
                        there when the window closes, or on V. `kepler replay check <replay>
                        --hashes <file>` compares them with the server's replay
  --relay <url>         with a project folder: plays it with others, peer to peer, with rollback. They
                        meet in a room of a relay, such as `kepler relay serve`, at an address such
                        as https://127.0.0.1:4434. Needs --cert-hash, which the relay prints,
                        --room, --players and --player. Goes with --replay and --no-post, or with
                        --hashes, --script and --replay: then it draws nothing, runs in real time,
                        and prints the state hash of each of the first ticks, as all peers have it
  --room <n>            with --relay: the room, any number that the players agree on
  --players <n>         with --relay: how many play, at most 16. The run starts once all are there
  --player <n>          with --relay: which of them this one is, from 0. The roles go to the players
                        in this order, as a server gives them to those who join
  --trace               with --join: writes a line to stderr every 5 seconds, with the delay from
                        an input to the snapshot that shows it, the frame time, and how many ticks
                        an input goes ahead of the newest snapshot. The delay and the count of
                        inputs waiting are estimates, marked ~: an input counts as shown once the
                        server acknowledged it and a snapshot of a later tick came. An input the
                        server refused, such as one that came too late, counts as shown too

In the window, beside the keys of the project:
  B            throw a ball, at a pile
  P            pause, and go on
  N            one tick
  Enter        start again
  C            put the camera back
  E            post effects off, and on again
  V            write a replay since the start, to --replay or else to run.replay. Once
               joined: the hashes restored from the server, to --hashes or else to restored.hashes
  Scroll or pinch to zoom, drag to turn the camera around a pile.";

/// What may go with a project folder.
const PROJECT_GOES: &str = "a project folder goes alone, with --frames, --script, --screenshot, \
--replay, --preset or --no-post, with --hashes and --script, with --bench, with --marks, or with \
--join, --cert-hash, --hashes, --no-post or --trace, or with --relay, --cert-hash, --room, --players, \
--player and --replay, and --no-post or --hashes and --script";

/// What `--relay` can't do without.
const RELAY_NEEDS: &str =
    "--relay, --cert-hash, --room, --players and --player go together, with a project folder";

#[derive(Debug, Default, PartialEq)]
struct Options {
    /// Of the pile, which plays instead of a project.
    bodies: Option<u16>,
    frames: Option<u64>,
    script: Option<PathBuf>,
    screenshot: Option<PathBuf>,
    replay: Option<PathBuf>,
    hashes: Option<u64>,
    figure: Option<u64>,
    marks: bool,
    no_post: bool,
    preset: Option<String>,
    bench: bool,
    join: Option<String>,
    cert_hash: Option<[u8; 32]>,
    /// With `--join`: where `--hashes` writes the hashes restored from the server.
    restored: Option<PathBuf>,
    /// With `--join`: writes what the delay and the frames do.
    trace: bool,
    /// The relay where the peers of a shared run meet, their room, how many they are and which of
    /// them this one is.
    relay: Option<String>,
    room: Option<u64>,
    players: Option<u32>,
    player: Option<u32>,
    /// A project folder to play.
    project: Option<PathBuf>,
}

/// `None` for `--help`. `beside` is the project that plays if no folder is named, as the player that
/// `kepler build` makes has one: it counts before the options are checked, but not for a pile or
/// the test model.
fn options(
    mut args: lexopt::Parser,
    beside: Option<PathBuf>,
) -> std::result::Result<Option<Options>, lexopt::Error> {
    use lexopt::prelude::{Long, Short, Value, ValueExt};
    let mut options = Options::default();
    // A number of ticks, or a file with --join, which may come later.
    let mut hashes = None;
    while let Some(arg) = args.next()? {
        match arg {
            Long("bodies") => options.bodies = Some(args.value()?.parse()?),
            Long("frames") => options.frames = Some(args.value()?.parse()?),
            Long("script") => options.script = Some(args.value()?.into()),
            Long("screenshot") => options.screenshot = Some(args.value()?.into()),
            Long("replay") => options.replay = Some(args.value()?.into()),
            Long("hashes") => hashes = Some(args.value()?),
            Long("figure") => options.figure = Some(args.value()?.parse()?),
            Long("marks") => options.marks = true,
            Long("no-post") => options.no_post = true,
            Long("preset") => options.preset = Some(args.value()?.string()?),
            Long("bench") => options.bench = true,
            Long("trace") => options.trace = true,
            Long("join") => options.join = Some(args.value()?.string()?),
            Long("relay") => options.relay = Some(args.value()?.string()?),
            Long("room") => options.room = Some(args.value()?.parse()?),
            Long("players") => options.players = Some(args.value()?.parse()?),
            Long("player") => options.player = Some(args.value()?.parse()?),
            Long("cert-hash") => {
                let hash = crate::join::certificate_hash(&args.value()?.string()?)?;
                options.cert_hash = Some(hash);
            }
            Long("help") | Short('h') => return Ok(None),
            Value(folder) if options.project.is_none() => options.project = Some(folder.into()),
            _ => return Err(arg.unexpected()),
        }
    }
    match hashes {
        Some(file) if options.join.is_some() => options.restored = Some(file.into()),
        Some(ticks) => options.hashes = Some(ticks.parse()?),
        None => {}
    }
    if options.project.is_none() && options.bodies.is_none() && options.figure.is_none() {
        options.project = beside;
    }
    let of_relay = [
        options.relay.is_some(),
        options.room.is_some(),
        options.players.is_some(),
        options.player.is_some(),
    ];
    let has_all = of_relay == [true; 4] && options.cert_hash.is_some() && options.project.is_some();
    if of_relay != [false; 4] && !has_all {
        return Err(RELAY_NEEDS.into());
    }
    if options.relay.is_none() && options.join.is_some() != options.cert_hash.is_some() {
        return Err("--join and --cert-hash go together".into());
    }
    let project = Options {
        project: options.project.clone(),
        frames: options.frames,
        script: options.script.clone(),
        screenshot: options.screenshot.clone(),
        replay: options.replay.clone(),
        preset: options.preset.clone(),
        no_post: options.no_post,
        ..Options::default()
    };
    let joins_project = Options {
        project: options.project.clone(),
        join: options.join.clone(),
        cert_hash: options.cert_hash,
        restored: options.restored.clone(),
        no_post: options.no_post,
        trace: options.trace,
        ..Options::default()
    };
    let shares_project = Options {
        project: options.project.clone(),
        relay: options.relay.clone(),
        cert_hash: options.cert_hash,
        room: options.room,
        players: options.players,
        player: options.player,
        replay: options.replay.clone(),
        hashes: options.hashes,
        script: options.script.clone(),
        // Without a picture, there is nothing to leave out.
        no_post: options.no_post && options.hashes.is_none(),
        ..Options::default()
    };
    let hashes_project = Options {
        project: options.project.clone(),
        hashes: options.hashes,
        script: options.script.clone(),
        ..Options::default()
    };
    let bench_project = Options {
        project: options.project.clone(),
        bench: true,
        ..Options::default()
    };
    let marks_project = Options {
        project: options.project.clone(),
        marks: true,
        ..Options::default()
    };
    let with_project = [
        &project,
        &joins_project,
        &hashes_project,
        &bench_project,
        &marks_project,
    ];
    let goes = if options.relay.is_some() {
        shares_project == options
    } else {
        with_project.contains(&&options)
    };
    if options.project.is_some() && !goes {
        return Err(PROJECT_GOES.into());
    }
    if options.join.is_some() && options.project.is_none() {
        return Err("--join needs a project folder".into());
    }
    if options.players > Some(kepler_runtime::MAX_PLAYERS) {
        return Err("--players can be at most 16".into());
    }
    if options.player.is_some() && options.player >= options.players {
        return Err("--player counts from 0, so it must be below --players".into());
    }
    if options.trace && options.join.is_none() {
        return Err("--trace needs --join".into());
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
    if let (Some(screenshot), Some(replay)) = (&options.screenshot, &options.replay)
        && file::is_same(screenshot, replay)
    {
        return Err("--screenshot and --replay need two files".into());
    }
    if options.script.is_some() && options.frames.is_none() && options.hashes.is_none() {
        return Err("--script needs --frames or --hashes".into());
    }
    if options.script.is_some() && options.project.is_none() {
        return Err("--script plays in a project folder".into());
    }
    if options.hashes.is_some() && options.frames.is_some() {
        return Err("--hashes draws no --frames".into());
    }
    if options.replay.is_some() && options.project.is_none() {
        return Err("--replay needs a project folder".into());
    }
    if options.marks && options.project.is_none() {
        return Err("--marks needs a project folder".into());
    }
    let alone = Options {
        figure: options.figure,
        ..Options::default()
    };
    if options.figure.is_some() && options != alone {
        return Err("--figure goes alone".into());
    }
    if options.preset.is_some() && (options.project.is_none() || options.frames.is_none()) {
        return Err(
            "--preset draws the frames of a project: it needs a project folder and --frames".into(),
        );
    }
    if options.bench && options.project.is_none() {
        return Err("--bench needs a project folder".into());
    }
    Ok(Some(options))
}

/// With `natives`, the blocks' systems are linked into the program, and without a project folder
/// it plays the folder `data`, relative to the program's folder.
pub fn run(natives: Option<(crate::Natives, &str)>) -> ExitCode {
    let beside = natives.map(|(_, data)| beside(data));
    let natives = natives.map(|(natives, _)| natives);
    let options = match options(lexopt::Parser::from_env(), beside) {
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
    if options.project.is_none() && options.bodies.is_none() && options.figure.is_none() {
        eprintln!("{NEEDS_PROJECT}");
        return ExitCode::from(USED_WRONG);
    }
    if let Err(e) = play(&options, natives) {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn play(options: &Options, natives: Option<crate::Natives>) -> Result {
    if let Some(ticks) = options.figure {
        for hash in figure::digests(ticks) {
            println!("{hash:016x}");
        }
        return Ok(());
    }
    if let Some(path) = &options.replay {
        file::may_replace(path)?;
    }
    if let Some(path) = &options.restored {
        file::may_replace_restored(path)?;
    }
    if let Some(folder) = &options.project {
        return play_project(folder, options, natives);
    }
    let Some(bodies) = options.bodies else {
        return Err(NEEDS_PROJECT.into());
    };
    match (options.hashes, options.frames) {
        (Some(ticks), _) => print(hashes::pile(bodies, ticks)?),
        (None, Some(frames)) => {
            let gpu = pollster::block_on(Gpu::new())?;
            let look = Look::plain();
            let out = picture::Out {
                look: &look,
                screenshot: options.screenshot.as_deref(),
                replay: None,
                post: !options.no_post,
                preset: options.preset.as_deref(),
            };
            let pile = scene::Pile { bodies };
            let orbit = Orbit::new(bodies);
            picture::play(&gpu, pile, orbit, &[], frames, out, vec![])
        }
        (None, None) => window::play_pile(bodies, !options.no_post),
    }
}

/// The folder `data` of the project that a native build plays, relative to the folder of this
/// program, where `kepler build` put the project's data. Relative to the current folder if the
/// program can't say where it is.
fn beside(data: &str) -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|folder| folder.join(data)))
        .unwrap_or_else(|| PathBuf::from(data))
}

/// Plays the project in `folder`, in a window or for `--frames` without one, or prints its
/// `--hashes`, or measures it for `--bench` or `--marks`. With `natives`, its blocks' systems are
/// native code, else their code is cooked to wasm.
fn play_project(folder: &Path, options: &Options, natives: Option<crate::Natives>) -> Result {
    use crate::project::PROJECT_SEED;
    if options.marks {
        let rows = marks::of_project(folder)?;
        print!("{}", marks::table(&rows));
        let over = rows.iter().filter(|r| !r.is_within_limit()).count();
        let said = format!("{over} of {} markers over their limit", rows.len());
        if over > 0 {
            return Err(said.into());
        }
        println!("{said}");
        return Ok(());
    }
    let (mut show, screens, table) = match natives {
        Some(natives) => crate::project::open_native(folder, PROJECT_SEED, natives)?,
        None => crate::project::open(folder, PROJECT_SEED)?,
    };
    let controls = crate::drive::Drive::new(show.project());
    let look = Look::read(folder, &show.project().presentation)?;
    let presses = options.script.as_deref().map(script::read).transpose()?;
    let presses = presses.unwrap_or_default();
    let peers = share_project(&mut show, options)?;
    if let (Some(ticks), Some(_)) = (options.hashes, &peers) {
        let player = Player::owned(show, peers);
        let (hashes, replay) = hashes::shared(player, controls, &presses, ticks)?;
        if let Some(path) = &options.replay {
            // Standard output has only the hashes.
            file::write(path, &replay)?;
        }
        return print(hashes);
    }
    if let Some(ticks) = options.hashes {
        return print(hashes::pressed(show, controls, &presses, ticks)?);
    }
    if options.bench {
        let gpu = pollster::block_on(Gpu::new())?;
        let cases = bench::cases_of(&look)?;
        let drawn = bench::Bench::played(&gpu, show, controls)?;
        return measure(&gpu, &cases, drawn);
    }
    let Some(frames) = options.frames else {
        let server = join_project(options)?.map(Owner::Server);
        // Joined, V and the end write the hashes restored from the server, else a replay.
        let written = options.restored.clone().or_else(|| options.replay.clone());
        let post = !options.no_post;
        return window::play_project(
            (show, controls),
            (screens, table),
            (look, post),
            peers.or(server),
            written,
        );
    };
    let gpu = pollster::block_on(Gpu::new())?;
    let out = picture::Out {
        look: &look,
        screenshot: options.screenshot.as_deref(),
        replay: options.replay.as_deref(),
        post: !options.no_post,
        preset: options.preset.as_deref(),
    };
    picture::play(&gpu, show, controls, &presses, frames, out, screens)
}

/// The run that a project's `--relay` shares with others, once the relay took the connection.
fn share_project(
    show: &mut crate::project::ProjectShow,
    options: &Options,
) -> Result<Option<Owner<crate::project::Played>>> {
    let (Some(url), Some(hash), Some(room), Some(players), Some(player)) = (
        &options.relay,
        options.cert_hash,
        options.room,
        options.players,
        options.player,
    ) else {
        return Ok(None);
    };
    let connection = kepler_wire::socket::connect(url, hash)
        .map_err(|e| format!("can't reach the relay at {url}: {e}"))?;
    let shared = crate::peers::Shared::new(show, connection, room, (player, players))?;
    Ok(Some(Owner::Peers(Box::new(shared))))
}

/// The server of a project's `--join`, once it took the hello. It asks for a seat, see
/// [`Remote::take_seat`](crate::join::Remote::take_seat).
fn join_project(
    options: &Options,
) -> Result<Option<Box<dyn crate::join::Server<kepler_runtime::Input>>>> {
    let (Some(url), Some(hash)) = (&options.join, options.cert_hash) else {
        return Ok(None);
    };
    let connection = kepler_wire::socket::connect(url, hash)
        .map_err(|e| format!("can't join the server at {url}: {e}"))?;
    let remote = crate::join::Remote::take_seat(connection)?;
    if options.trace {
        return Ok(Some(Box::new(remote.traced(|line| eprintln!("{line}")))));
    }
    Ok(Some(Box::new(remote)))
}

/// See [`bench`]. Each try measures every case once, so that a graphics card that speeds up or
/// slows down meanwhile treats them alike. The fastest try counts for each case.
fn measure(gpu: &Gpu, cases: &[bench::Case], mut drawn: bench::Bench) -> Result {
    use std::time::Instant;
    let mut times = vec![f64::MAX; cases.len()];
    // A graphics card that rested runs slower at first.
    let warm = Instant::now();
    while warm.elapsed().as_secs_f64() < bench::WARM_UP {
        drawn.draw(gpu)?;
        gpu.wait()?;
    }
    for _ in 0..bench::TRIES {
        for (case, best) in cases.iter().zip(&mut times) {
            drawn.set(gpu, case)?;
            for _ in 0..5 {
                drawn.draw(gpu)?;
            }
            gpu.wait()?;
            let start = Instant::now();
            for _ in 0..bench::FRAMES {
                drawn.draw(gpu)?;
            }
            gpu.wait()?;
            let each = start.elapsed().as_secs_f64() * 1000.0 / f64::from(bench::FRAMES);
            *best = best.min(each);
        }
    }
    let (table, fits) = bench::verdict(cases, &times, &gpu.name());
    print!("{table}");
    if fits {
        Ok(())
    } else {
        Err("a frame or a post effect takes longer than its budget".into())
    }
}

fn print(hashes: Vec<u64>) -> Result {
    for hash in hashes {
        println!("{hash:016x}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> std::result::Result<Option<Options>, String> {
        options(lexopt::Parser::from_args(args), None).map_err(|e| e.to_string())
    }

    /// A player that `kepler build` made plays the project beside it with what goes with a
    /// project, but not with a pile or the test model.
    #[test]
    fn the_project_beside_takes_what_goes_with_a_project() {
        let built = |args: &[&str]| {
            options(lexopt::Parser::from_args(args), Some("beside".into()))
                .map_err(|e| e.to_string())
        };
        let hash = "ab".repeat(32);
        for args in [
            &["--join", "https://x:1", "--cert-hash", &hash][..],
            &["--frames", "5", "--script", "a.json"],
            &["--frames", "5", "--replay", "a.replay"],
            &["--marks"],
        ] {
            let options = built(args).unwrap().unwrap();
            assert_eq!(options.project, Some("beside".into()), "{args:?}");
        }
        let named = built(&["mine"]).unwrap().unwrap();
        assert_eq!(named.project, Some("mine".into()));
        for alone in [&["--bodies", "5"][..], &["--figure", "9"]] {
            assert_eq!(built(alone).unwrap().unwrap().project, None, "{alone:?}");
        }
        // Without one, they still need a folder.
        assert_eq!(
            parse(&["--marks"]).unwrap_err(),
            "--marks needs a project folder"
        );
    }

    /// A preset draws frames of a project, so it is refused where it would be ignored.
    #[test]
    fn a_preset_needs_a_project_and_frames() {
        let said = "--preset draws the frames of a project: it needs a project folder and --frames";
        for bad in [
            &["--preset", "low", "my-project"][..],
            &["--preset", "low", "--bodies", "5", "--frames", "9"],
            &["--preset", "low", "--figure", "9"],
        ] {
            let got = parse(bad).unwrap_err();
            assert!(
                got == said || got == PROJECT_GOES || got == "--figure goes alone",
                "{bad:?}: {got}"
            );
        }
        assert_eq!(
            parse(&["--preset", "low", "--bodies", "5", "--frames", "9"]).unwrap_err(),
            said
        );
        let good = parse(&["--preset", "low", "--frames", "9", "my-project"])
            .unwrap()
            .unwrap();
        assert_eq!(good.preset.as_deref(), Some("low"));
    }

    /// A project joins the server of a project, with what goes with --join but --model.
    #[test]
    fn a_project_joins_a_server() {
        let hash = "ab".repeat(32);
        let joins = ["my-project", "--join", "https://x:1", "--cert-hash", &hash];
        let options = parse(&joins).unwrap().unwrap();
        assert_eq!(options.project, Some("my-project".into()));
        assert_eq!(options.join.as_deref(), Some("https://x:1"));
        let with = [
            &joins[..],
            &["--hashes", "a.hashes", "--no-post", "--trace"],
        ]
        .concat();
        let options = parse(&with).unwrap().unwrap();
        assert_eq!(options.restored, Some("a.hashes".into()));
        assert!(options.no_post && options.trace);
        for bad in [&["--marks"][..], &["--frames", "9"], &["--bodies", "3"]] {
            let said = parse(&[&joins[..], bad].concat()).unwrap_err();
            assert_eq!(said, PROJECT_GOES, "{bad:?}");
        }
    }

    #[test]
    fn join_takes_a_url_and_the_hash_of_the_certificate() {
        let hash = "ab".repeat(32);
        let joins = [
            "my-project",
            "--join",
            "https://127.0.0.1:4433",
            "--cert-hash",
            &hash,
        ];
        let options = parse(&joins).unwrap().unwrap();
        assert_eq!(options.join.as_deref(), Some("https://127.0.0.1:4433"));
        assert_eq!(options.cert_hash, Some([0xab; 32]));
        let with = parse(&[&joins[..], &["--no-post"]].concat());
        assert!(with.unwrap().unwrap().no_post);
        let traced = parse(&[&joins[..], &["--trace"]].concat());
        assert!(traced.unwrap().unwrap().trace);
        assert_eq!(parse(&["--trace"]).unwrap_err(), "--trace needs --join");
        // The client can't tell a refused input from one that ran, and the help says so.
        let help = USAGE.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(help.contains("estimates, marked ~"), "{help}");
        assert!(help.contains("refused, such as one that came too late, counts as shown"));
        let said = parse(&["my-project", "--join", "https://127.0.0.1:4433"]).unwrap_err();
        assert_eq!(said, "--join and --cert-hash go together");
        let said = parse(&joins[1..]).unwrap_err();
        assert_eq!(said, "--join needs a project folder");
        let said = parse(&["--cert-hash", "12"]).unwrap_err();
        assert!(said.contains("isn't a SHA-256"), "{said}");
    }

    #[test]
    fn hashes_is_a_file_once_joined() {
        let hash = "ab".repeat(32);
        // Before --join as after it.
        let joined = [
            "my-project",
            "--hashes",
            "a.hashes",
            "--join",
            "https://x:1",
        ];
        let options = parse(&[&joined[..], &["--cert-hash", &hash]].concat());
        let options = options.unwrap().unwrap();
        assert_eq!(options.restored, Some(PathBuf::from("a.hashes")));
        assert_eq!(options.hashes, None);
        let options = parse(&["--hashes", "12"]).unwrap().unwrap();
        assert_eq!((options.hashes, options.restored), (Some(12), None));
        assert!(parse(&["--hashes", "a.hashes"]).is_err());
    }

    #[test]
    fn hashes_of_a_join_keep_another_file() {
        let folder = std::env::temp_dir().join(format!("kepler-cli-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let notes = folder.join("notes.txt");
        std::fs::write(&notes, "mine").unwrap();
        let options = Options {
            join: Some("https://127.0.0.1:1".into()),
            cert_hash: Some([0; 32]),
            restored: Some(notes.clone()),
            ..Options::default()
        };
        let said = play(&options, None).unwrap_err().to_string();
        assert!(said.ends_with("has no hashes, so it is kept"), "{said}");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_certificate_hash_is_checked() {
        let said = parse(&["--cert-hash", "12"]).unwrap_err();
        assert!(said.contains("isn't a SHA-256"), "{said}");
    }

    /// What a shared run needs, and what goes with it.
    #[test]
    fn a_project_is_shared_through_a_relay() {
        let hash = "ab".repeat(32);
        let shares = [
            "my-project",
            "--relay",
            "https://x:1",
            "--cert-hash",
            &hash,
            "--room",
            "7",
            "--players",
            "2",
            "--player",
            "1",
        ];
        let options = parse(&shares).unwrap().unwrap();
        assert_eq!(options.relay.as_deref(), Some("https://x:1"));
        assert_eq!(
            (options.room, options.players, options.player),
            (Some(7), Some(2), Some(1))
        );
        for good in [
            &["--replay", "a.replay", "--no-post"][..],
            &["--hashes", "9", "--script", "a.json", "--replay", "a"],
        ] {
            let options = parse(&[&shares[..], good].concat());
            assert!(options.is_ok(), "{good:?}: {options:?}");
        }
        for bad in [
            &["--frames", "9"][..],
            &["--join", "https://x:2"],
            &["--hashes", "9", "--no-post"],
            &["--marks"],
        ] {
            let said = parse(&[&shares[..], bad].concat()).unwrap_err();
            assert_eq!(said, PROJECT_GOES, "{bad:?}");
        }
        // Each of them alone, and all but each.
        for at in (1..shares.len()).step_by(2) {
            let without = [&shares[..at], &shares[at + 2..]].concat();
            assert_eq!(parse(&without).unwrap_err(), RELAY_NEEDS, "{without:?}");
        }
        assert_eq!(parse(&shares[1..]).unwrap_err(), RELAY_NEEDS);
        assert!(parse(&["my-project", "--room", "7"]).is_err());
        for (players, player, why) in [
            ("17", "1", "--players can be at most 16"),
            ("2", "2", "--player counts from 0"),
            ("0", "0", "--player counts from 0"),
        ] {
            let mut wrong = shares;
            (wrong[8], wrong[10]) = (players, player);
            let said = parse(&wrong).unwrap_err();
            assert!(said.starts_with(why), "{said}");
        }
    }

    #[test]
    fn a_server_that_isnt_there_says_so() {
        // A port that nobody listens on, of this machine.
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let url = format!("https://127.0.0.1:{}", socket.local_addr().unwrap().port());
        drop(socket);
        let options = Options {
            join: Some(url.clone()),
            cert_hash: Some([0; 32]),
            ..Options::default()
        };
        let said = join_project(&options).err().unwrap().to_string();
        assert!(said.starts_with(&format!("can't join the server at {url}")));
        assert!(join_project(&Options::default()).unwrap().is_none());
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
            "--replay",
            "a.replay",
            "--no-post",
            "--preset",
            "low",
            "my-project",
        ])
        .unwrap();
        let want = Options {
            bodies: None,
            frames: Some(9),
            script: Some("a.json".into()),
            screenshot: Some("a.png".into()),
            replay: Some("a.replay".into()),
            hashes: None,
            figure: None,
            marks: false,
            no_post: true,
            preset: Some("low".into()),
            bench: false,
            join: None,
            cert_hash: None,
            restored: None,
            trace: false,
            relay: None,
            room: None,
            players: None,
            player: None,
            project: Some("my-project".into()),
        };
        assert_eq!(good, Some(want));
        let project = parse(&["my-project"]).unwrap().unwrap();
        assert_eq!(project.project, Some("my-project".into()));
        let shot = ["--frames", "9", "--screenshot", "a.png", "my-project"];
        let shot = parse(&shot).unwrap().unwrap();
        assert_eq!(shot.project, Some("my-project".into()));
        assert_eq!(shot.frames, Some(9));
        assert_eq!(parse(&["--figure", "9"]).unwrap().unwrap().figure, Some(9));
        let marks = parse(&["--marks", "my-project"]).unwrap().unwrap();
        assert!(marks.marks && marks.project.is_some());
        let pile = parse(&["--bodies", "5", "--frames", "9"]).unwrap().unwrap();
        assert_eq!((pile.bodies, pile.frames), (Some(5), Some(9)));
        let bench = parse(&["--bench", "my-project"]).unwrap().unwrap();
        assert!(bench.bench && bench.project.is_some());
        let hashes = parse(&["my-project", "--hashes", "5", "--script", "a.json"]);
        let hashes = hashes.unwrap().unwrap();
        assert_eq!((hashes.hashes, hashes.script.is_some()), (Some(5), true));
        for bad in [
            &["--screenshot", "a.png"][..],
            &["--script", "a.json"],
            &["--frames", "0"],
            &[
                "my-project",
                "--frames",
                "9",
                "--screenshot",
                "a",
                "--replay",
                "./a",
            ],
            &["--hashes", "9", "--frames", "9"],
            &["--bodies", "10001"],
            &["--bodies", "5", "--replay", "a.replay"],
            &["--bodies", "5", "--frames", "9", "--script", "a.json"],
            &["--hashes", "5", "--replay", "a.replay"],
            &["--bodies", "-1"],
            &["a", "b"],
            &["my-project", "--bodies", "5"],
            &["my-project", "--replay", "a.replay", "--hashes", "5"],
            &["my-project", "--hashes", "5", "--frames", "9"],
            &["my-project", "--bench", "--hashes", "5"],
            &["my-project", "--marks", "--frames", "9"],
            &["--hashes", "5", "--script", "a.json"],
            &["--bench"],
            &["--marks"],
            &["--model", "a.glb"],
            &["--controls"],
            &["--reset-keys"],
            &["--bench", "--frames", "9"],
            &["--figure", "9", "--frames", "9"],
            &["--figure", "9", "my-project"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    /// Without a project, the player says in one sentence what it needs.
    #[test]
    fn without_a_project_the_player_says_what_it_needs() {
        let said = play(&Options::default(), None).unwrap_err().to_string();
        assert_eq!(said, NEEDS_PROJECT);
        assert_eq!(said.matches(". ").count(), 0, "one sentence");
    }
}
