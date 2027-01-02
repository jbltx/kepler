use crate::{
    Result,
    arena::{ArenaShow, screens},
    bench, bubbles,
    figure::{self, Character, Characters},
    file,
    follow::{self, Follow},
    hashes,
    look::Look,
    marks,
    orbit::Orbit,
    picture, remap, scene, script, window,
};
use kepler_arena::{DOCUMENTS, Setup};
use kepler_render::Gpu;
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};

const USED_WRONG: u8 = 2;

/// The end of the name of a marker file, beside the model file that it marks: `hero.glb` has
/// `hero.glb.markers.json`. `build.rs` embeds arena's by the same name.
const MARKERS_SUFFIX: &str = ".markers.json";

const USAGE: &str = "usage: kepler-player [options] [project folder]

  <project folder>      plays the project in this folder, the one with its project.toml. Its
                        InputMapping documents bind the keys to the actions of its first role, its
                        screens read its resources by name, and its first camera rig follows. Goes
                        alone, or with --frames, --script, --screenshot and --no-post, with --hashes
                        and --script, or with --bench. With --join,
                        it joins the server of the project, such as `kepler serve-game <project>`,
                        and the keys send the actions of the role that the server gives

  --bodies <n>          plays a pile of this many bodies instead of arena, at most 10000
  --frames <n>          plays this many ticks without a window, and says how long they took
  --script <file>       presses the keys of a playtest, such as games/arena/legacy/playtests/*.json
  --screenshot <file>   writes the last of these frames as a PNG
  --replay <file>       writes a replay of arena when the run ends or the window closes. `kepler
                        replay` can check, branch, compare and explain it
  --hashes <n>          prints the state hash of each of this many ticks, and draws nothing. A project
                        plays the keys of --script, or none, and arena or a pile fixed keys
  --model <file>        draws arena's characters with this glTF model, a GLB file, instead of
                        arena's hero and goblin. Its clips named idle, walk, cast, hit and death
                        follow what each character does. A file beside it with `.markers.json`
                        added to its name changes the markers of its first clip
  --marks               plays each clip of arena's characters, or of --model, at arena's speeds, and
                        prints how far each marker misses its constraint, such as how far a planted
                        foot slides. `cargo xtask anim` runs it
  --figure <n>          prints a hash of the skinned test model at each of this many ticks, and
                        draws nothing
  --bubble <n>          prints where goblin-1's speech bubble should be and where it is, at each of
                        this many ticks, in pixels of a frame of 1920 x 1080, and draws nothing
  --key <change>        changes a key of arena for the next runs in the window, such as
                        `Fire:Mouse.LeftButton:Key.F`. With `:swap` at the end, the action that has
                        the new key gets the old one
  --reset-keys          gives arena the keys of its documents again
  --controls            prints arena's controls menu, with the keys of the last run
  --no-post             draws without post effects, which games/arena/render/post.toml lists
  --preset <name>       without a window: draws with this preset of the game's
                        presets, and its settings menu open
  --bench               with a project folder: measures a frame of the project with each post effect
                        of its look, and fails if one takes longer than its budget
  --join <url>          joins the arena that a server runs, such as `kepler serve-game`, at an
                        address such as https://127.0.0.1:4433. It shows the server's run, and the
                        first player that joined drives the hero. Needs --cert-hash
  --cert-hash <hash>    the SHA-256 of the server's certificate, which `kepler serve-game` prints
  --hashes <file>       with --join: writes the state hash of each tick restored from the server
                        there when the window closes, or on V. `kepler replay check <replay>
                        --hashes <file>` compares them with the server's replay
  --trace               with --join: writes a line to stderr every 5 seconds, with the delay from
                        an input to the snapshot that shows it, the frame time, and how many ticks
                        an input goes ahead of the newest snapshot. The delay and the count of
                        inputs waiting are estimates, marked ~: an input counts as shown once the
                        server acknowledged it and a snapshot of a later tick came. An input the
                        server refused, such as one that came too late, counts as shown too

In the window:
  W A S D      walk
  Left click   cast a fireball at the nearest goblin
  B            throw a ball, at a pile
  P            pause, and go on
  N            one tick
  Enter        start again
  C            put the camera back, or only the zoom in arena
  E            post effects off, and on again
  V            write a replay since the start, to --replay or else to run.replay. Once
               joined: the hashes restored from the server, to --hashes or else to restored.hashes
  Scroll or pinch to zoom, drag to turn the camera around a pile.";

/// What may go with a project folder.
const PROJECT_GOES: &str = "a project folder goes alone, with --frames, --script, --screenshot or \
--no-post, with --hashes and --script, with --bench, or with --join, --cert-hash, --hashes, --no-post \
or --trace";

#[derive(Debug, Default, PartialEq)]
struct Options {
    /// Of the pile. `None` plays arena.
    bodies: Option<u16>,
    frames: Option<u64>,
    script: Option<PathBuf>,
    screenshot: Option<PathBuf>,
    replay: Option<PathBuf>,
    hashes: Option<u64>,
    key: Option<String>,
    reset_keys: bool,
    model: Option<PathBuf>,
    figure: Option<u64>,
    marks: bool,
    bubble: Option<u64>,
    controls: bool,
    no_post: bool,
    preset: Option<String>,
    bench: bool,
    join: Option<String>,
    cert_hash: Option<[u8; 32]>,
    /// With `--join`: where `--hashes` writes the hashes restored from the server.
    restored: Option<PathBuf>,
    /// With `--join`: writes what the delay and the frames do.
    trace: bool,
    /// A project folder to play.
    project: Option<PathBuf>,
}

/// `None` for `--help`.
fn options(mut args: lexopt::Parser) -> std::result::Result<Option<Options>, lexopt::Error> {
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
            Long("key") => options.key = Some(args.value()?.string()?),
            Long("reset-keys") => options.reset_keys = true,
            Long("model") => options.model = Some(args.value()?.into()),
            Long("figure") => options.figure = Some(args.value()?.parse()?),
            Long("marks") => options.marks = true,
            Long("bubble") => options.bubble = Some(args.value()?.parse()?),
            Long("controls") => options.controls = true,
            Long("no-post") => options.no_post = true,
            Long("preset") => options.preset = Some(args.value()?.string()?),
            Long("bench") => options.bench = true,
            Long("trace") => options.trace = true,
            Long("join") => options.join = Some(args.value()?.string()?),
            Long("cert-hash") => {
                let hash = crate::join::certificate_hash(&args.value()?.string()?)?;
                options.cert_hash = Some(hash);
            }
            Long("help") | Short('h') => return Ok(None),
            Value(folder) if options.project.is_none() => options.project = Some(folder.into()),
            _ => return Err(arg.unexpected()),
        }
    }
    if options.join.is_some() != options.cert_hash.is_some() {
        return Err("--join and --cert-hash go together".into());
    }
    match hashes {
        Some(file) if options.join.is_some() => options.restored = Some(file.into()),
        Some(ticks) => options.hashes = Some(ticks.parse()?),
        None => {}
    }
    let project = Options {
        project: options.project.clone(),
        frames: options.frames,
        script: options.script.clone(),
        screenshot: options.screenshot.clone(),
        no_post: options.no_post,
        ..Options::default()
    };
    // A project joins the server of a project, without --model.
    let joins_project = Options {
        project: options.project.clone(),
        join: options.join.clone(),
        cert_hash: options.cert_hash,
        restored: options.restored.clone(),
        no_post: options.no_post,
        trace: options.trace,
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
    if options.project.is_some()
        && ![&project, &joins_project, &hashes_project, &bench_project].contains(&&options)
    {
        return Err(PROJECT_GOES.into());
    }
    let joins = Options {
        join: options.join.clone(),
        cert_hash: options.cert_hash,
        restored: options.restored.clone(),
        model: options.model.clone(),
        no_post: options.no_post,
        trace: options.trace,
        ..Options::default()
    };
    if options.join.is_some() && options != joins && options != joins_project {
        return Err("--join goes alone, or with --hashes, --model, --no-post or --trace".into());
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
    if options.script.is_some() && options.hashes.is_some() && options.project.is_none() {
        return Err("--hashes plays a --script only in a project folder".into());
    }
    if options.hashes.is_some() && options.frames.is_some() {
        return Err("--hashes draws no --frames".into());
    }
    if options.replay.is_some() && (options.hashes.is_some() || options.bodies.is_some()) {
        return Err("--replay goes with arena, and not with --hashes or --bodies".into());
    }
    let plays = [&options.frames, &options.hashes]
        .iter()
        .any(|o| o.is_some())
        || [&options.script, &options.screenshot, &options.replay]
            .iter()
            .any(|o| o.is_some())
        || options.bodies.is_some()
        || options.model.is_some();
    if (options.key.is_some() || options.reset_keys) && plays {
        return Err("--key and --reset-keys change the keys, and play nothing".into());
    }
    if options.key.is_some() && options.reset_keys {
        return Err("--key or --reset-keys, not both".into());
    }
    if options.model.is_some() && (options.hashes.is_some() || options.bodies.is_some()) {
        return Err("--model goes with arena, and not with --hashes or --bodies".into());
    }
    let with_model = Options {
        marks: true,
        model: options.model.clone(),
        ..Options::default()
    };
    if options.marks && options != with_model {
        return Err("--marks goes alone or with --model".into());
    }
    let alone = Options {
        controls: true,
        ..Options::default()
    };
    if options.controls && options != alone {
        return Err("--controls goes alone".into());
    }
    let alone = Options {
        figure: options.figure,
        ..Options::default()
    };
    if options.figure.is_some() && options != alone {
        return Err("--figure goes alone".into());
    }
    let alone = Options {
        bubble: options.bubble,
        ..Options::default()
    };
    if options.bubble.is_some() && options != alone {
        return Err("--bubble goes alone".into());
    }
    if options.bench && options != bench_project {
        return Err("--bench goes alone with a project folder".into());
    }
    if options.bench && options.project.is_none() {
        return Err("--bench needs a project folder".into());
    }
    Ok(Some(options))
}

/// With `natives`, the blocks' systems are linked into the program, and without a project folder
/// it plays [`BESIDE`].
pub fn run(natives: Option<crate::Natives>) -> ExitCode {
    let options = match options(lexopt::Parser::from_env()) {
        Ok(Some(mut options)) => {
            if natives.is_some() && options.project.is_none() {
                options.project = Some(beside());
            }
            options
        }
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("{e}\n\n{USAGE}");
            return ExitCode::from(USED_WRONG);
        }
    };
    if let Err(e) = play(&options, natives) {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn play(options: &Options, natives: Option<crate::Natives>) -> Result {
    if options.controls {
        let documents = crate::menu::documents(&DOCUMENTS);
        for line in crate::menu::Menu::kept(documents, follow::KEPT).lines() {
            println!("{line}");
        }
        return Ok(());
    }
    if options.key.is_some() || options.reset_keys {
        return change_keys(options);
    }
    if options.marks {
        let characters = characters(options)?.ok_or("no characters")?;
        let rows = marks::rows(&characters);
        print!("{}", marks::table(&rows));
        let over = rows.iter().filter(|r| !r.is_within_limit()).count();
        println!("{over} of {} markers over their limit", rows.len());
        return Ok(());
    }
    if let Some(ticks) = options.figure {
        for hash in figure::digests(ticks) {
            println!("{hash:016x}");
        }
        return Ok(());
    }
    if let Some(ticks) = options.bubble {
        let numbers = bubbles::track(ticks)?;
        for tick in numbers.chunks(bubbles::NUMBERS) {
            let line: Vec<String> = tick.iter().map(|n| format!("{n:.3}")).collect();
            println!("{}", line.join(" "));
        }
        let (worst, ticks) = bubbles::worst(&numbers)?;
        eprintln!("the bubble was {worst:.3} pixels from its goblin at most, in {ticks} ticks");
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
    match (options.hashes, options.frames) {
        (Some(ticks), _) => print_hashes(options.bodies, ticks),
        (None, Some(frames)) => without_window(options, frames),
        (None, None) => window::play(
            options.bodies,
            characters(options)?,
            options.replay.clone().or_else(|| options.restored.clone()),
            !options.no_post,
            join(options)?,
        ),
    }
}

/// The seed of a project in the player. A replay of the window isn't kept yet, so any seed does.
const PROJECT_SEED: u64 = 7;

/// The folder of the project that a native build plays, beside its program: `kepler build` copies
/// the project's data there.
pub const BESIDE: &str = "project";

/// [`BESIDE`], next to this program, or in the current folder if the program can't say where it is.
fn beside() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|folder| folder.join(BESIDE)))
        .unwrap_or_else(|| PathBuf::from(BESIDE))
}

/// Plays the project in `folder`, in a window or for `--frames` without one, or prints its
/// `--hashes`, or measures it for `--bench`. With `natives`, its blocks' systems are native code,
/// else their code is cooked to wasm.
fn play_project(folder: &Path, options: &Options, natives: Option<crate::Natives>) -> Result {
    let (show, screens, table) = match natives {
        Some(natives) => crate::project::open_native(folder, PROJECT_SEED, natives)?,
        None => crate::project::open(folder, PROJECT_SEED)?,
    };
    let controls = crate::drive::Drive::new(show.project());
    let look = Look::read(folder, &show.project().presentation)?;
    let presses = options.script.as_deref().map(script::read).transpose()?;
    let presses = presses.unwrap_or_default();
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
        let server = join_project(options)?;
        let restored = options.restored.clone();
        let post = !options.no_post;
        return window::play_project(
            (show, controls),
            (screens, table),
            (look, post),
            server,
            restored,
        );
    };
    let gpu = pollster::block_on(Gpu::new())?;
    let out = picture::Out {
        look: &look,
        screenshot: options.screenshot.as_deref(),
        replay: None,
        post: !options.no_post,
        preset: options.preset.as_deref(),
    };
    picture::play(&gpu, show, controls, &presses, frames, out, screens)
}

/// The server of `--join`, once it took the hello.
fn join(options: &Options) -> Result<Option<Box<dyn crate::join::Server<kepler_arena::Input>>>> {
    remote(options, false)
}

/// The server of a project's `--join`, once it took the hello. It asks for a seat, see
/// [`Remote::take_seat`](crate::join::Remote::take_seat).
fn join_project(
    options: &Options,
) -> Result<Option<Box<dyn crate::join::Server<kepler_runtime::Input>>>> {
    remote(options, true)
}

/// The server of `--join`, asking it for a seat if `seat`.
fn remote<I: serde::Serialize>(
    options: &Options,
    seat: bool,
) -> Result<Option<Box<dyn crate::join::Server<I>>>> {
    let (Some(url), Some(hash)) = (&options.join, options.cert_hash) else {
        return Ok(None);
    };
    let connection = kepler_wire::socket::connect(url, hash)
        .map_err(|e| format!("can't join the server at {url}: {e}"))?;
    let remote = if seat {
        crate::join::Remote::take_seat(connection)?
    } else {
        crate::join::Remote::join(connection)?
    };
    if options.trace {
        return Ok(Some(Box::new(remote.traced(|line| eprintln!("{line}")))));
    }
    Ok(Some(Box::new(remote)))
}

/// From `--model`, or else the sample's own. A pile has none.
fn characters(options: &Options) -> Result<Option<Characters>> {
    if options.bodies.is_some() {
        return Ok(None);
    }
    let Some(path) = &options.model else {
        return Ok(Some(Characters::arena()));
    };
    Ok(Some(Characters::all(read_model(
        path,
        &crate::arena::states(),
    )?)))
}

/// The model in `path`, with the marker file beside it if there is one, and the clips and roles
/// of the project's `states`.
fn read_model(path: &Path, states: &kepler_anim::States) -> Result<Character> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut beside = path.as_os_str().to_owned();
    beside.push(MARKERS_SUFFIX);
    let beside = PathBuf::from(beside);
    let markers = match std::fs::read_to_string(&beside) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", beside.display()).into()),
    };
    let character = Character::new(&bytes, markers.as_deref(), states)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(character)
}

fn without_window(options: &Options, frames: u64) -> Result {
    let presses = options.script.as_deref().map(script::read).transpose()?;
    let presses = presses.unwrap_or_default();
    let gpu = pollster::block_on(Gpu::new())?;
    let look = crate::arena::look();
    let mut out = picture::Out {
        look: &look,
        screenshot: options.screenshot.as_deref(),
        replay: None,
        post: !options.no_post,
        preset: options.preset.as_deref(),
    };
    if let Some(bodies) = options.bodies {
        let pile = scene::Pile { bodies };
        let orbit = Orbit::new(bodies);
        return picture::play(&gpu, pile, orbit, &presses, frames, out, vec![]);
    }
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS)?);
    let follow = Follow::new(&setup);
    out.replay = options.replay.as_deref();
    let show = ArenaShow::new(setup).with_characters(characters(options)?);
    picture::play(&gpu, show, follow, &presses, frames, out, screens()?)
}

/// See [`bench`]. Each try measures every case once, so that a graphics card that speeds up or
/// slows down meanwhile treats them alike. The fastest try counts for each case.
fn measure(gpu: &Gpu, cases: &[bench::Case], mut drawn: bench::Bench) -> Result {
    use std::time::Instant;
    let mut times = vec![f64::MAX; cases.len()];
    // A graphics card that rested runs slower at first.
    let warm = Instant::now();
    while warm.elapsed().as_secs_f64() < bench::WARM_UP {
        drawn.draw(gpu);
        gpu.wait()?;
    }
    for _ in 0..bench::TRIES {
        for (case, best) in cases.iter().zip(&mut times) {
            drawn.set(gpu, case)?;
            for _ in 0..5 {
                drawn.draw(gpu);
            }
            gpu.wait()?;
            let start = Instant::now();
            for _ in 0..bench::FRAMES {
                drawn.draw(gpu);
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

fn change_keys(options: &Options) -> Result {
    let setup = Setup::from_texts(&DOCUMENTS)?;
    let mut remaps = follow::kept(&setup);
    if let Some(change) = &options.key {
        println!("{}", remap::change(&mut remaps, change)?);
    } else {
        remaps.reset()?;
        println!("arena has the keys of its documents again");
    }
    Ok(())
}

/// Of a pile with `bodies`, or else of the sample that the web page checks (#948).
fn print_hashes(bodies: Option<u16>, ticks: u64) -> Result {
    print(match bodies {
        Some(bodies) => hashes::pile(bodies, ticks)?,
        None => crate::arena::hashes(ticks)?,
    })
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
        options(lexopt::Parser::from_args(args)).map_err(|e| e.to_string())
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
        for bad in [
            &["--model", "a.glb"][..],
            &["--frames", "9"],
            &["--bodies", "3"],
        ] {
            let said = parse(&[&joins[..], bad].concat()).unwrap_err();
            assert_eq!(said, PROJECT_GOES, "{bad:?}");
        }
    }

    #[test]
    fn join_takes_a_url_and_the_hash_of_the_certificate() {
        let hash = "ab".repeat(32);
        let options = parse(&["--join", "https://127.0.0.1:4433", "--cert-hash", &hash]);
        let options = options.unwrap().unwrap();
        assert_eq!(options.join.as_deref(), Some("https://127.0.0.1:4433"));
        assert_eq!(options.cert_hash, Some([0xab; 32]));
        let with = parse(&["--join", "https://x:1", "--cert-hash", &hash, "--no-post"]);
        assert!(with.unwrap().unwrap().no_post);
        let traced = parse(&["--join", "https://x:1", "--cert-hash", &hash, "--trace"]);
        assert!(traced.unwrap().unwrap().trace);
        assert_eq!(parse(&["--trace"]).unwrap_err(), "--trace needs --join");
        // The client can't tell a refused input from one that ran, and the help says so.
        let help = USAGE.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(help.contains("estimates, marked ~"), "{help}");
        assert!(help.contains("refused, such as one that came too late, counts as shown"));
        let said = parse(&["--join", "https://127.0.0.1:4433"]).unwrap_err();
        assert_eq!(said, "--join and --cert-hash go together");
        let said = parse(&[
            "--join",
            "https://x:1",
            "--cert-hash",
            &hash,
            "--bodies",
            "3",
        ]);
        assert_eq!(
            said.unwrap_err(),
            "--join goes alone, or with --hashes, --model, --no-post or --trace"
        );
        let said = parse(&["--cert-hash", "12"]).unwrap_err();
        assert!(said.contains("isn't a SHA-256"), "{said}");
    }

    #[test]
    fn hashes_is_a_file_once_joined() {
        let hash = "ab".repeat(32);
        // Before --join as after it.
        let joined = ["--hashes", "a.hashes", "--join", "https://x:1"];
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
        let said = join(&options).err().unwrap().to_string();
        assert!(
            said.starts_with(&format!("can't join the server at {url}")),
            "{said}"
        );
        let said = join_project(&options).err().unwrap().to_string();
        assert!(said.starts_with(&format!("can't join the server at {url}")));
        assert!(join_project(&Options::default()).unwrap().is_none());
        assert!(join(&Options::default()).unwrap().is_none());
    }

    /// `--model`, and so `cargo xtask anim --model`, reads the marker file beside the model.
    #[test]
    fn a_model_comes_with_the_marker_file_beside_it() {
        let folder = std::env::temp_dir().join(format!("kepler-markers-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let model = folder.join("figure.glb");
        std::fs::write(&model, kepler_anim::TEST_FIGURE).unwrap();
        let states = kepler_anim::States::new("rest = \"a\"\n[[state]]\nname = \"a\"\n").unwrap();
        let names = |c: &Character| {
            let markers = &c.model.clips[0].markers;
            markers.iter().map(|m| m.name.clone()).collect::<Vec<_>>()
        };
        let without = read_model(&model, &states).unwrap();
        assert!(!names(&without).contains(&"head".to_owned()));
        let beside = folder.join(format!("figure.glb{}", MARKERS_SUFFIX));
        let text = r#"{ "markers": [{ "name": "head", "bone": "upper",
            "constraint": { "kind": "look", "target": "foe", "axis": [0, 0, 1] },
            "windows": [[0, 0.5]] }] }"#;
        std::fs::write(&beside, text).unwrap();
        let with = read_model(&model, &states).unwrap();
        assert!(
            names(&with).contains(&"head".to_owned()),
            "{:?}",
            names(&with)
        );
        std::fs::write(
            &beside,
            r#"{ "markers": [{ "name": "a", "bone": "Tail" }] }"#,
        )
        .unwrap();
        let refused = read_model(&model, &states).unwrap_err().to_string();
        assert!(refused.contains("no bone Tail"), "{refused}");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_bubble_is_tracked_without_a_window() {
        let options = parse(&["--bubble", "3"]).unwrap().unwrap();
        play(&options, None).unwrap();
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
        ])
        .unwrap();
        let want = Options {
            bodies: None,
            frames: Some(9),
            script: Some("a.json".into()),
            screenshot: Some("a.png".into()),
            replay: Some("a.replay".into()),
            hashes: None,
            key: None,
            reset_keys: false,
            model: None,
            figure: None,
            marks: false,
            bubble: None,
            controls: false,
            no_post: true,
            preset: Some("low".into()),
            bench: false,
            join: None,
            cert_hash: None,
            restored: None,
            trace: false,
            project: None,
        };
        assert_eq!(good, Some(want));
        assert!(parse(&["--controls"]).unwrap().unwrap().controls);
        let project = parse(&["my-project"]).unwrap().unwrap();
        assert_eq!(project.project, Some("my-project".into()));
        let shot = ["--frames", "9", "--screenshot", "a.png", "my-project"];
        let shot = parse(&shot).unwrap().unwrap();
        assert_eq!(shot.project, Some("my-project".into()));
        assert_eq!(shot.frames, Some(9));
        let model = parse(&["--model", "hero.glb", "--frames", "9"])
            .unwrap()
            .unwrap();
        assert_eq!(model.model, Some("hero.glb".into()));
        assert_eq!(parse(&["--figure", "9"]).unwrap().unwrap().figure, Some(9));
        assert_eq!(parse(&["--bubble", "9"]).unwrap().unwrap().bubble, Some(9));
        let marks = parse(&["--marks", "--model", "a.glb"]).unwrap().unwrap();
        assert!(marks.marks && marks.model.is_some());
        let key = parse(&["--key", "Fire:Mouse.LeftButton:Key.F"])
            .unwrap()
            .unwrap();
        assert_eq!(key.key.as_deref(), Some("Fire:Mouse.LeftButton:Key.F"));
        assert!(parse(&["--reset-keys"]).unwrap().unwrap().reset_keys);
        let bench = parse(&["--bench", "my-project"]).unwrap().unwrap();
        assert!(bench.bench && bench.project.is_some());
        let hashes = parse(&["my-project", "--hashes", "5", "--script", "a.json"]);
        let hashes = hashes.unwrap().unwrap();
        assert_eq!((hashes.hashes, hashes.script.is_some()), (Some(5), true));
        for bad in [
            &["--screenshot", "a.png"][..],
            &["--script", "a.json"],
            &["--frames", "0"],
            &["--frames", "9", "--screenshot", "a", "--replay", "./a"],
            &["--hashes", "9", "--frames", "9"],
            &["--bodies", "10001"],
            &["--bodies", "5", "--replay", "a.replay"],
            &["--hashes", "5", "--replay", "a.replay"],
            &["--bodies", "-1"],
            &["a", "b"],
            &["my-project", "--bodies", "5"],
            &["my-project", "--replay", "a.replay"],
            &["my-project", "--hashes", "5", "--frames", "9"],
            &["my-project", "--bench", "--hashes", "5"],
            &["--hashes", "5", "--script", "a.json"],
            &["--bench"],
            &["my-project", "--model", "a.glb"],
            &["--key", "Fire:Mouse.LeftButton:Key.F", "--frames", "9"],
            &["--reset-keys", "--bodies", "5"],
            &["--bench", "--frames", "9"],
            &["--reset-keys", "--key", "Fire:Mouse.LeftButton:Key.F"],
            &["--key"],
            &["--model", "a.glb", "--bodies", "5"],
            &["--model", "a.glb", "--hashes", "5"],
            &["--figure", "9", "--frames", "9"],
            &["--figure", "9", "--model", "a.glb"],
            &["--marks", "--frames", "9"],
            &["--bubble", "9", "--frames", "9"],
            &["--controls", "--reset-keys"],
            &["--controls", "--frames", "9"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
