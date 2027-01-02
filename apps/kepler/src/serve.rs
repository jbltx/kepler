//! `kepler serve-game <project>`: runs a project for clients on other processes or devices, over
//! the WebTransport sockets of `kepler-wire`, as decision 6 says. `kepler-server`'s `Host` runs
//! it, see [`project`].

pub mod project;

use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    path::PathBuf,
    process::ExitCode,
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};

use kepler_server::{Config, Player};
use kepler_wire::socket::{Connection, Listener};
use lexopt::{Arg, Parser, ValueExt};

use crate::{
    games::Start as _,
    lag::{Lag, Lagged},
    play::{DONE, Failure, exit, may_replace, wrong},
    project::{Folder, Natives},
};

/// The options of both servers, after what each says of its project.
macro_rules! options {
    () => {
        "  --port <port>    the UDP port: 4433 if you don't say, 0 for any free one
  --lan            listens on the local network too, so that another device can join. Without it,
                   only this machine can
  --tick-rate <n>  ticks a second, 60 if you don't say
  --players <n>    the most players at once, 8 if you don't say
  --ticks <n>      stops after this many ticks
  --out <file>     writes the replay of the run there when it stops
  --keep <n>       the replay keeps at least the last n ticks, 3600 if you don't say. 0 keeps the
                   whole run, and the server's memory then grows for as long as it runs
  --lag <ms>       delays what the server sends and what it receives by this many milliseconds,
                   each way, through kepler-netsim: a round trip takes twice as long. 0 if you
                   don't say, at most 10000
  --loss <percent> drops this percent of the datagrams each way, 0 if you don't say. A lost
                   packet of a reliable message is sent again, one simulated round trip later

At the start it makes a new self-signed certificate and prints its SHA-256. A client needs it to
join. Ctrl+C stops the server. With --lag or --loss, it then lets what is on its way arrive, and
waits a little for each player to keep the last tick."
    };
}

const USAGE: &str = concat!(
    "usage: kepler serve-game <project> [--port <port>] [--lan] [--tick-rate <n>]
                         [--players <n>] [--ticks <n>] [--out <file>] [--keep <n>]
                         [--lag <ms>] [--loss <percent>]

Runs a project for players on other programs and devices, over WebTransport.

  <project>        a project folder, with its project.toml: the runtime runs it, and its roles say
                   who sends which actions. A player asks for a seat, reliably, with `take person`
                   or `take agent`, and the server answers `seat <n> <role>`, or `watch` if no role
                   takes it. An agent plays it with `kepler play <project> --join <url> --cert-hash
                   <hash>`
",
    options!()
);

/// The usage of the server that `kepler build` makes.
const SHIPPED_USAGE: &str = concat!(
    "usage: <server> [--port <port>] [--lan] [--tick-rate <n>] [--players <n>] [--ticks <n>]
                [--out <file>] [--keep <n>] [--lag <ms>] [--loss <percent>]

Runs the project it was built with for players on other programs and devices, over WebTransport,
with the systems of its blocks as native code. The player of the same build joins it with --join
and --cert-hash, and `kepler serve-game` of the project gives the same state hashes. A player asks
for a seat, reliably, with `take person` or `take agent`, and the server answers
`seat <n> <role>`, or `watch` if no role takes it.

",
    options!()
);

/// The seed of each run, so that the same documents give the same first state. A joining player
/// starts from it too.
pub(crate) const SEED: u64 = 7;
const PORT: u16 = 4433;
const MOST_PLAYERS: usize = 64;
/// The most ticks the server runs at once to catch up. If it fell further behind, it gives up the
/// ticks it missed instead of rushing them: a burst of ticks reaches the clients as a jump.
const CATCH_UP: u32 = 3;
/// The most simulated lag, in milliseconds.
const MOST_LAG: u32 = 10_000;
/// How long a lagged server waits, past two round trips, for each player to keep the last tick.
const SETTLE: Duration = Duration::from_secs(2);

#[derive(Debug, PartialEq)]
struct Options {
    folder: PathBuf,
    port: u16,
    lan: bool,
    tick_rate: u32,
    players: usize,
    ticks: Option<u64>,
    out: Option<PathBuf>,
    keep: u64,
    lag: Lag,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            folder: PathBuf::new(),
            port: PORT,
            lan: false,
            tick_rate: 60,
            players: Config::DEFAULT.most_players,
            ticks: None,
            out: None,
            keep: Config::DEFAULT.keep,
            lag: Lag::default(),
        }
    }
}

pub fn run(mut args: Parser) -> ExitCode {
    let served = parse(&mut args, None).and_then(|options| match options {
        Some(options) => serve(&options, None),
        None => {
            println!("{USAGE}");
            Ok(DONE)
        }
    });
    exit(served, "serve-game")
}

/// What `kepler build` put beside its server.
struct Shipped {
    /// The systems of the project's blocks, linked into the server.
    natives: Natives,
    /// The player of the same build, which joins.
    player: PathBuf,
}

/// Runs the server that `kepler build` makes, with the arguments of the command line. It serves
/// the project in the folder `data`, relative to its own folder, with the systems of its blocks
/// from `natives` as native code, and says to join with the program `player`, in the same folder.
/// It takes the options of `kepler serve-game`, and checks the wire as it does.
pub fn serve_native(natives: Natives, data: &str, player: &str) -> ExitCode {
    ExitCode::from(serve_shipped(Parser::from_env(), natives, data, player))
}

/// [`serve_native`] with `args`: the exit code.
fn serve_shipped(mut args: Parser, natives: Natives, data: &str, player: &str) -> u8 {
    let shipped = Shipped {
        natives,
        player: beside(player),
    };
    let served = parse(&mut args, Some(beside(data))).and_then(|options| match options {
        Some(options) => serve(&options, Some(&shipped)),
        None => {
            println!("{SHIPPED_USAGE}");
            Ok(DONE)
        }
    });
    served.unwrap_or_else(|Failure(code, why)| {
        eprintln!("{why}");
        if code == crate::play::USED_WRONG {
            eprintln!("Run it with --help for how to use it.");
        }
        code
    })
}

/// `path`, relative to the folder of this program, or to the current folder if the program can't
/// say where it is.
fn beside(path: &str) -> PathBuf {
    let folder = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf));
    folder.unwrap_or_default().join(path)
}

/// `None` for `--help`. With `shipped`, the project is that folder, and none may be named.
fn parse(args: &mut Parser, shipped: Option<PathBuf>) -> Result<Option<Options>, Failure> {
    let mut options = Options::default();
    let fixed = shipped.is_some();
    let mut folder = shipped;
    while let Some(arg) = args.next()? {
        match arg {
            Arg::Long("help") | Arg::Short('h') => return Ok(None),
            Arg::Value(_) if fixed => {
                return Err(wrong(
                    "this server serves the project that it was built with, and takes no folder",
                ));
            }
            Arg::Value(named) if folder.is_none() => folder = Some(PathBuf::from(named)),
            Arg::Long("port") => options.port = args.value()?.parse()?,
            Arg::Long("lan") => options.lan = true,
            Arg::Long("tick-rate") => options.tick_rate = args.value()?.parse()?,
            Arg::Long("players") => options.players = args.value()?.parse()?,
            Arg::Long("ticks") => options.ticks = Some(args.value()?.parse()?),
            Arg::Long("out") => options.out = Some(PathBuf::from(args.value()?)),
            Arg::Long("keep") => options.keep = args.value()?.parse()?,
            Arg::Long("lag") => options.lag.millis = args.value()?.parse()?,
            Arg::Long("loss") => options.lag.loss = args.value()?.parse()?,
            other => return Err(other.unexpected().into()),
        }
    }
    options.folder = folder.ok_or_else(|| wrong("say which project to serve: its folder"))?;
    if !(1..=1000).contains(&options.tick_rate) {
        return Err(wrong("--tick-rate takes 1 to 1000 ticks a second"));
    }
    if !(1..=MOST_PLAYERS).contains(&options.players) {
        return Err(wrong(format!("--players takes 1 to {MOST_PLAYERS}")));
    }
    if options.lag.millis > MOST_LAG {
        return Err(wrong(format!("--lag takes 0 to {MOST_LAG} milliseconds")));
    }
    if options.lag.loss > 100 {
        return Err(wrong("--loss takes 0 to 100 percent"));
    }
    Ok(Some(options))
}

struct Seat {
    player: Player,
    connection: Lagged<Connection>,
}

/// When each tick is due: one each `tick` from `origin`, unless the server fell behind.
struct Pace {
    origin: Instant,
    tick: Duration,
    /// The ticks that ran.
    done: u64,
}

impl Pace {
    fn new(origin: Instant, tick: Duration) -> Self {
        Pace {
            origin,
            tick,
            done: 0,
        }
    }

    /// When the next tick should run.
    fn due(&self) -> Instant {
        self.origin + self.tick * u32::try_from(self.done + 1).unwrap_or(u32::MAX)
    }

    /// The next tick runs `now`. If that is more than [`CATCH_UP`] ticks late, the ticks it missed
    /// are given up, so that it doesn't rush them, and this says how late it was.
    fn ran(&mut self, now: Instant) -> Option<Duration> {
        let late = now.saturating_duration_since(self.due());
        self.done += 1;
        if late > self.tick * CATCH_UP {
            self.origin += late;
            return Some(late);
        }
        None
    }
}

/// Serves the project of `options`: cooked to wasm, or with the systems of `shipped`.
fn serve(options: &Options, shipped: Option<&Shipped>) -> Result<u8, Failure> {
    let folder = options.folder.as_path();
    if !crate::project::is_project(folder) {
        return Err(wrong(format!(
            "{} has no project.toml, so it isn't a project",
            folder.display()
        )));
    }
    if let Some(out) = &options.out {
        may_replace(out)?;
    }
    let (project, join) = match shipped {
        Some(shipped) => (
            Folder::read_native(folder, shipped.natives)?,
            shipped.player.display().to_string(),
        ),
        None => (
            Folder::read(folder)?,
            format!("kepler play {}", folder.display()),
        ),
    };
    project::serve(options, project, &join)
}

/// Binds the server's socket and prints how to join `what`: with the program `join`, since only
/// a player of the project reads its snapshots.
fn listen(options: &Options, what: &str, join: &str) -> Result<Listener, Failure> {
    let failed = |why: String| Failure(crate::play::FAILED, why);
    let ip: IpAddr = if options.lan {
        Ipv4Addr::UNSPECIFIED.into()
    } else {
        Ipv4Addr::LOCALHOST.into()
    };
    let listener = Listener::bind(SocketAddr::new(ip, options.port))
        .map_err(|e| failed(format!("can't listen on {ip}:{}: {e}", options.port)))?;
    let port = listener
        .local_addr()
        .map_err(|e| failed(e.to_string()))?
        .port();
    let hash = hex(&listener.certificate_hash());
    println!(
        "{what} runs on https://127.0.0.1:{port}, {} ticks a second, for at most {} players",
        options.tick_rate, options.players
    );
    let lan = options.lan.then(lan_address);
    if let Some(lan) = lan {
        match lan {
            Some(lan) => println!(
                "it is reachable from the network: other devices join on https://{lan}:{port}"
            ),
            None => println!(
                "it is reachable from the network: other devices join on this machine's address, \
                 port {port}"
            ),
        }
    }
    println!("the certificate's SHA-256 is {hash}");
    println!("join with: {join} --join https://127.0.0.1:{port} --cert-hash {hash}");
    Ok(listener)
}

/// How long a lagged server waits for what it sent to arrive: two round trips and [`SETTLE`].
fn linger(lag: Lag) -> Duration {
    Duration::from_millis(u64::from(lag.millis) * 4) + SETTLE
}

/// When the simulated network next delivers something to a socket.
fn next_out(seats: &[Seat], start: Instant) -> Option<Instant> {
    let out = seats.iter().filter_map(|s| s.connection.next_out()).min()?;
    Some(start + Duration::from_micros(out))
}

fn pump(seats: &mut [Seat], now: u64) {
    for seat in seats {
        seat.connection.pump(now);
    }
}

fn micros(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// This machine's address on the network it would reach others through. Connecting a UDP socket
/// sends nothing: it only asks the system for a route.
pub(crate) fn lan_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

#[cfg(unix)]
pub(crate) fn stop_on_signal(stop: &Arc<AtomicBool>) -> io::Result<()> {
    for signal in signal_hook::consts::TERM_SIGNALS {
        signal_hook::flag::register(*signal, Arc::clone(stop))?;
    }
    Ok(())
}

/// There, Ctrl+C ends the process without a replay.
#[cfg(not(unix))]
pub(crate) fn stop_on_signal(_: &Arc<AtomicBool>) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Result<Option<Options>, String> {
        let mut parser = Parser::from_args(args.iter().copied());
        parse(&mut parser, None).map_err(|Failure(_, why)| why)
    }

    #[test]
    fn options_have_defaults_and_limits() {
        let said = parsed(&[]).unwrap_err();
        assert!(said.contains("say which project"), "{said}");
        assert_eq!(parsed(&["--help"]).unwrap(), None);
        let folder = PathBuf::from("p");
        let options = parsed(&["p"]).unwrap().unwrap();
        assert_eq!(
            options,
            Options {
                folder: folder.clone(),
                ..Options::default()
            }
        );
        let options = parsed(&[
            "p",
            "--port",
            "0",
            "--lan",
            "--tick-rate",
            "30",
            "--players",
            "2",
            "--ticks",
            "5",
            "--out",
            "run.replay",
            "--keep",
            "0",
        ])
        .unwrap()
        .unwrap();
        assert_eq!(
            options,
            Options {
                folder,
                port: 0,
                lan: true,
                tick_rate: 30,
                players: 2,
                ticks: Some(5),
                out: Some("run.replay".into()),
                keep: 0,
                lag: Lag::default(),
            }
        );
        let options = parsed(&["p", "--lag", "150", "--loss", "5"])
            .unwrap()
            .unwrap();
        assert_eq!(
            options.lag,
            Lag {
                millis: 150,
                loss: 5
            }
        );
        let said = parsed(&["p", "--lag", "10001"]).unwrap_err();
        assert_eq!(said, "--lag takes 0 to 10000 milliseconds");
        let said = parsed(&["p", "--loss", "101"]).unwrap_err();
        assert_eq!(said, "--loss takes 0 to 100 percent");
        assert!(parsed(&["p", "--lag", "-1"]).is_err());
        let said = parsed(&["p", "--tick-rate", "0"]).unwrap_err();
        assert_eq!(said, "--tick-rate takes 1 to 1000 ticks a second");
        let said = parsed(&["p", "--players", "65"]).unwrap_err();
        assert_eq!(said, "--players takes 1 to 64");
        assert!(parsed(&["a", "b"]).is_err());
        // The hub took only a game's run as its stage.
        assert!(parsed(&["p", "--hub"]).is_err());
        assert!(parsed(&["p", "--port", "x"]).is_err());
    }

    /// The server of a build serves its own project with serve-game's options, and no other.
    #[test]
    fn a_built_server_serves_its_own_project() {
        let shipped = |args: &[&str]| {
            let mut parser =
                Parser::from_iter(std::iter::once("server").chain(args.iter().copied()));
            parse(&mut parser, Some("data".into())).map_err(|Failure(code, why)| (code, why))
        };
        let options = shipped(&["--port", "0", "--ticks", "5"]).unwrap().unwrap();
        assert_eq!(options.folder, PathBuf::from("data"));
        assert_eq!((options.port, options.ticks), (0, Some(5)));
        let (code, said) = shipped(&["other"]).unwrap_err();
        assert_eq!(code, crate::play::USED_WRONG);
        assert!(said.contains("takes no folder"), "{said}");
        assert!(shipped(&["--help"]).unwrap().is_none());
        assert!(SHIPPED_USAGE.contains("--lag <ms>") && USAGE.contains("--lag <ms>"));
        assert!(beside("x").ends_with("x"));
    }

    /// The server of a build runs its project with the systems linked into it, a few ticks, and
    /// says so; it refuses a folder, and a project whose block it lacks.
    #[test]
    fn a_built_server_runs_its_project_natively() {
        // An absolute folder stays as it is beside the program.
        let project = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../crates/sim/runtime/tests/project"
        );
        let served = |natives: Natives, args: &[&str]| {
            let args = Parser::from_iter(std::iter::once("server").chain(args.iter().copied()));
            serve_shipped(args, natives, project, "player")
        };
        const DRIFT: Natives = &[("drift", kepler_runtime_test_drift::SCRIPT, 1)];
        assert_eq!(served(DRIFT, &["--port", "0", "--ticks", "2"]), DONE);
        assert_eq!(served(DRIFT, &["--help"]), DONE);
        assert_eq!(served(DRIFT, &["other"]), crate::play::USED_WRONG);
        assert_eq!(served(&[], &["--port", "0"]), crate::play::USED_WRONG);
    }

    #[test]
    fn only_a_project_is_served() {
        let options = Options {
            folder: "/nowhere/at/all".into(),
            ..Options::default()
        };
        let Err(Failure(code, why)) = serve(&options, None) else {
            panic!("a folder without a project.toml was served");
        };
        assert_eq!(code, crate::play::USED_WRONG);
        assert!(why.contains("isn't a project"), "{why}");
    }

    #[test]
    fn a_late_server_catches_up_a_few_ticks_and_gives_up_the_rest() {
        let tick = Duration::from_millis(10);
        let start = Instant::now();
        let mut pace = Pace::new(start, tick);
        assert_eq!(pace.due(), start + tick);
        assert_eq!(pace.ran(start + tick), None);
        // 25 ms late: it runs the next ticks at once until it is on time.
        assert_eq!(pace.ran(start + tick * 2 + tick * 5 / 2), None);
        assert_eq!(pace.due(), start + tick * 3);
        // 200 ms late: it would run 20 ticks at once, so it starts again from now.
        let now = start + tick * 23;
        assert_eq!(pace.ran(now), Some(tick * 20));
        assert_eq!(pace.due(), now + tick);
        assert_eq!(pace.done, 3);
    }

    #[test]
    fn a_hash_is_lowercase_hex() {
        assert_eq!(hex(&[0, 0xab, 0x10]), "00ab10");
        assert_eq!(micros(Duration::from_millis(3)), 3_000);
    }
}
