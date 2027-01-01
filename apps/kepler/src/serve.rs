//! `kepler serve-game`: runs a game for clients on other processes or devices, over the
//! WebTransport sockets of `kepler-wire`, as decision 6 says. `kepler-server`'s `Host` runs it.
//! With `--hub` it hosts the hub of the project too, whose player sessions drive the goblins.

pub mod project;
mod stage;

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    path::{Path, PathBuf},
    process::ExitCode,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant},
};

use kepler_arena::{Arena, Input};
use kepler_hub::{Found, Limits, Others, Server};
use kepler_replay::Game;
use kepler_server::{Config, Host, Note, Player, Rules};
use kepler_wire::socket::{Connection, Listener};
use lexopt::{Arg, Parser, ValueExt};

use crate::{
    audit,
    games::{Documents, Start},
    hub::find_project,
    lag::{Lag, Lagged},
    play::{DONE, Failure, exit, may_replace, write, wrong},
    player,
};
use stage::Calls;

const USAGE: &str = "usage: kepler serve-game [<folder>] [--port <port>] [--lan] [--tick-rate <n>]
                         [--players <n>] [--ticks <n>] [--out <file>] [--keep <n>]
                         [--lag <ms>] [--loss <percent>]
                         [--hub [--project <folder>]
                                [--listen <ip>:<port> --cert <pem> --key <pem> [--shared-address]]]

Runs a game for players on other programs and devices, over WebTransport.

  <folder>         a project folder, with its project.toml: the runtime runs it, and its roles say
                   who sends which actions. A player asks for a seat, reliably, with `take person`
                   or `take agent`, and the server answers `seat <n> <role>`, or `watch` if no role
                   takes it. An agent plays it with `kepler play <folder> --join <url> --cert-hash
                   <hash>`. --hub doesn't host a project's run yet.
                   A folder without a project.toml is arena's, with the documents in its
                   entities/. Without a folder, the arena that this program was built with: the
                   first player that joins drives the hero, and the others watch
  --port <port>    the UDP port: 4433 if you don't say, 0 for any free one
  --lan            listens on the local network too, so that another device can join. Without it,
                   only this machine can
  --tick-rate <n>  ticks a second, 60 if you don't say. Arena's tick is 1/60 s of its time, so
                   another rate plays it faster or slower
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
  --hub            hosts the hub of the project too, with this run as its stage: its player
                   sessions drive the goblins, with decisions and words. They go into the run at a
                   tick, so the replay has them and every player sees them. Players can't send them
  --project <folder>
                   the project of the hub. Otherwise this folder, or the next one above it with a
                   .kepler/hub.json, which must name the agents and give them the role player
  --listen, --cert, --key, --shared-address
                   let agents on other machines into the hub, as for `kepler hub serve`

A Claude session joins the hub as a player, from the project's folder (see docs/characters.md):
  kepler hub --as claude open --role player \"play goblin-1\"
  echo '{\"type\":\"drive\",\"game\":\"arena\",\"character\":\"goblin-1\"}' | kepler hub --as claude call
  echo '{\"type\":\"sense\"}' | kepler hub --as claude call
  echo '{\"type\":\"act\",\"action\":{\"walk\":[1,0]}}' | kepler hub --as claude call
  echo '{\"type\":\"act\",\"action\":{\"say\":\"Who goes there?\"}}' | kepler hub --as claude call
or through `kepler mcp`, which gives it the same as tools. A decision holds for 120 ticks.
An agent also plays as a player on the wire, without a hub: `kepler play --join <url>
--cert-hash <hash> [--as goblin-1]`. Such a player plays the goblin that it asks for, unless
another player does.

At the start it makes a new self-signed certificate and prints its SHA-256. A client needs it to
join, such as `kepler-player --join <url> --cert-hash <hash>`, or the web player's page with
`?join=<url>&hash=<hash>`. It prints the page's address with both filled in: the page of
`node apps/player/web/run.mjs` on this machine, and with --lan that of `run.mjs --lan`, which
another device opens over HTTPS. Ctrl+C stops the server. With --lag or --loss, it then lets what
is on its way arrive, and waits a little for each player to keep the last tick.";

/// As `kepler play arena --hub`, so that the same documents give the same first state.
const SEED: u64 = crate::live::SEED;
const PORT: u16 = 4433;
const MOST_PLAYERS: usize = 64;
/// The most ticks the server runs at once to catch up. If it fell further behind, it gives up the
/// ticks it missed instead of rushing them: a burst of ticks reaches the clients as a jump.
const CATCH_UP: u32 = 3;
/// What the server sends reliably to a player that watches, and to one that drives again. The
/// player's `join.rs` reads it: a player that watches sends no inputs.
const WATCH: &[u8] = b"watch";
const DRIVE: &[u8] = b"drive";
/// What a player sends reliably to play a goblin, followed by its name: `play goblin-1`. The server
/// answers with the same words once the player plays it, or with [`NOT`] and why.
const PLAY: &str = "play ";
const NOT: &str = "not ";
/// Where `apps/player/web/run.mjs` serves the web player's page.
const PAGE_PORT: u16 = 8114;
/// How long the server waits at most, while a hub runs, before it answers the calls of sessions.
const POLL: Duration = Duration::from_millis(5);
/// The most simulated lag, in milliseconds.
const MOST_LAG: u32 = 10_000;
/// How long a lagged server waits, past two round trips, for each player to keep the last tick.
const SETTLE: Duration = Duration::from_secs(2);

#[derive(Debug, PartialEq)]
struct Options {
    folder: Option<PathBuf>,
    port: u16,
    lan: bool,
    tick_rate: u32,
    players: usize,
    ticks: Option<u64>,
    out: Option<PathBuf>,
    keep: u64,
    lag: Lag,
    hub: Option<HubOptions>,
}

/// The hub that `--hub` hosts.
#[derive(Debug, Default, PartialEq)]
struct HubOptions {
    project: Option<PathBuf>,
    /// `--listen`, `--cert` and `--key`.
    others: Option<(SocketAddr, PathBuf, PathBuf)>,
    shared_address: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            folder: None,
            port: PORT,
            lan: false,
            tick_rate: 60,
            players: Config::DEFAULT.most_players,
            ticks: None,
            out: None,
            keep: Config::DEFAULT.keep,
            lag: Lag::default(),
            hub: None,
        }
    }
}

pub fn run(mut args: Parser) -> ExitCode {
    let served = parse(&mut args).and_then(|options| match options {
        Some(options) => serve(&options),
        None => {
            println!("{USAGE}");
            Ok(DONE)
        }
    });
    exit(served, "serve-game")
}

/// `None` for `--help`.
fn parse(args: &mut Parser) -> Result<Option<Options>, Failure> {
    let mut options = Options::default();
    let mut hub = HubOptions::default();
    let (mut on, mut only_hub) = (false, None);
    let (mut listen, mut cert, mut key) = (None, None, None);
    while let Some(arg) = args.next()? {
        if let Arg::Long(name @ ("project" | "listen" | "cert" | "key" | "shared-address")) = arg {
            only_hub = Some(name.to_owned());
        }
        match arg {
            Arg::Long("help") | Arg::Short('h') => return Ok(None),
            Arg::Value(folder) if options.folder.is_none() => {
                options.folder = Some(PathBuf::from(folder));
            }
            Arg::Long("port") => options.port = args.value()?.parse()?,
            Arg::Long("lan") => options.lan = true,
            Arg::Long("tick-rate") => options.tick_rate = args.value()?.parse()?,
            Arg::Long("players") => options.players = args.value()?.parse()?,
            Arg::Long("ticks") => options.ticks = Some(args.value()?.parse()?),
            Arg::Long("out") => options.out = Some(PathBuf::from(args.value()?)),
            Arg::Long("keep") => options.keep = args.value()?.parse()?,
            Arg::Long("lag") => options.lag.millis = args.value()?.parse()?,
            Arg::Long("loss") => options.lag.loss = args.value()?.parse()?,
            Arg::Long("hub") => on = true,
            Arg::Long("project") => hub.project = Some(PathBuf::from(args.value()?)),
            Arg::Long("listen") => listen = Some(args.value()?.parse()?),
            Arg::Long("cert") => cert = Some(PathBuf::from(args.value()?)),
            Arg::Long("key") => key = Some(PathBuf::from(args.value()?)),
            Arg::Long("shared-address") => hub.shared_address = true,
            other => return Err(other.unexpected().into()),
        }
    }
    if on {
        hub.others = match (listen, cert, key) {
            (None, None, None) => None,
            (Some(address), Some(cert), Some(key)) => Some((address, cert, key)),
            _ => {
                let why = "other machines need TLS. Use --listen, --cert and --key together";
                return Err(wrong(why));
            }
        };
        if hub.shared_address && hub.others.is_none() {
            return Err(wrong(
                "--shared-address is about other machines. Use it with --listen",
            ));
        }
        options.hub = Some(hub);
    } else if let Some(name) = only_hub {
        return Err(wrong(format!("--{name} belongs to the hub: add --hub")));
    }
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

/// Arena's documents: those of the game folder, or those built in.
fn documents(folder: Option<&Path>) -> Result<Documents, Failure> {
    let Some(folder) = folder else {
        return Ok(Documents::built_in().expect("arena has its own"));
    };
    let entities = folder.join("entities");
    if !entities.is_dir() {
        return Err(wrong(format!(
            "{} has no entities/, so it isn't a game folder of arena",
            folder.display()
        )));
    }
    Documents::read(&entities)
}

/// Who drives what. The hero: the first player that joined and is still there, and that plays no
/// goblin. A goblin: the player that asked for it with [`PLAY`], such as an agent through
/// `kepler play --join … --as goblin-1`. With `--hub`, the hub's sessions decide for goblins too,
/// see [`stage`].
#[derive(Clone, Default)]
struct Driver {
    hero: Rc<Cell<Option<Player>>>,
    goblins: Rc<RefCell<BTreeMap<Player, String>>>,
    /// The goblin that each player asked for, until its inputs that wait have run. The host checks
    /// the rules only when an input comes, so an input for the hero or the old goblin that went in
    /// after the switch would drive what the player no longer plays.
    asked: Rc<RefCell<BTreeMap<Player, String>>>,
    /// The last tick at which an input of each player waits in the host.
    waits: Rc<RefCell<BTreeMap<Player, u64>>>,
}

impl Driver {
    /// The player that drives the hero next: the first that is still there and plays no goblin.
    fn next_hero(&self, mut players: impl Iterator<Item = Player>) -> Option<Player> {
        let goblins = self.goblins.borrow();
        players.find(|player| !goblins.contains_key(player))
    }

    /// An input of the player waits in the host for tick `at`.
    fn queued(&self, player: Player, at: u64) {
        let mut waits = self.waits.borrow_mut();
        let last = waits.entry(player).or_default();
        *last = (*last).max(at);
    }

    /// Takes the goblins asked for whose players have no input left that runs at tick `next` or
    /// later: those switch now.
    fn due(&self, next: u64) -> Vec<(Player, String)> {
        let waits = self.waits.borrow();
        let ran = |player: &Player| waits.get(player).is_none_or(|at| *at < next);
        let mut asked = self.asked.borrow_mut();
        let due: Vec<Player> = asked.keys().copied().filter(ran).collect();
        due.into_iter()
            .filter_map(|player| asked.remove(&player).map(|name| (player, name)))
            .collect()
    }

    /// Forgets a player that left.
    fn forget(&self, player: Player) {
        self.goblins.borrow_mut().remove(&player);
        self.asked.borrow_mut().remove(&player);
        self.waits.borrow_mut().remove(&player);
    }
}

impl Rules<Input> for Driver {
    fn allows(&self, player: Player, input: &Input) -> bool {
        // A player that switches sends nothing until it did.
        if self.asked.borrow().contains_key(&player) {
            return false;
        }
        match input {
            Input::Move(_) | Input::Press(_) | Input::Restart => self.hero.get() == Some(player),
            Input::Decide { character, .. } | Input::Say { character, .. } => {
                self.goblins.borrow().get(&player) == Some(character)
            }
        }
    }
}

struct Seat {
    player: Player,
    connection: Lagged<Connection>,
    /// Set once the host refused the player: the seat stays until its refusal crossed the
    /// simulated network and the socket sent it, or until the player closed, or until then, so
    /// that the player learns why.
    refused: Option<Instant>,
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

fn serve(options: &Options) -> Result<u8, Failure> {
    if let Some(folder) = options.folder.as_deref()
        && crate::project::is_project(folder)
    {
        return project::serve(options, folder);
    }
    let failed = |why: String| Failure(crate::play::FAILED, why);
    if let Some(out) = &options.out {
        may_replace(out)?;
    }
    let documents = documents(options.folder.as_deref())?;
    let config = Config {
        tick_micros: 1_000_000 / options.tick_rate,
        most_players: options.players,
        keep: options.keep,
        ..Config::DEFAULT
    };
    let driver = Driver::default();
    let mut host = Host::with_rules(
        documents.start(SEED)?,
        documents.header(SEED)?,
        config,
        driver.clone(),
    )
    .map_err(|e| failed(e.to_string()))?;
    let calls = match &options.hub {
        Some(hub) => Some(start_hub(hub)?),
        None => None,
    };

    let mut listener = listen(options, "arena", None)?;
    let stop = Arc::new(AtomicBool::new(false));
    stop_on_signal(&stop).map_err(|e| failed(e.to_string()))?;

    let tick = Duration::from_micros(config.tick_micros.into());
    let start = Instant::now();
    let mut pace = Pace::new(start, tick);
    let mut seats: Vec<Seat> = vec![];
    while options.ticks.is_none_or(|ticks| pace.done < ticks) && !stop.load(SeqCst) {
        let due = pace.due();
        // Takes new players while it waits for the tick, and hands each socket what the
        // simulated network delivers meanwhile.
        loop {
            let mut wake = next_out(&seats, start).map_or(due, |out| out.min(due));
            if let Some(calls) = &calls {
                calls.answer(&mut host);
                wake = wake.min(Instant::now() + POLL);
            }
            let left = wake.saturating_duration_since(Instant::now());
            if let Some(connection) = listener.wait_accept(left) {
                let player = host.connect();
                let seed = SEED ^ u64::from(player.0);
                let clock = Box::new(move || micros(start.elapsed()));
                let connection = Lagged::new(connection, options.lag, seed, clock);
                seats.push(Seat {
                    player,
                    connection,
                    refused: None,
                });
            }
            pump(&mut seats, micros(start.elapsed()));
            if Instant::now() >= due {
                break;
            }
        }
        if let Some(stalled) = pace.ran(Instant::now()) {
            eprintln!(
                "the server stalled for {} ms at tick {}, and skips the ticks it missed",
                stalled.as_millis(),
                host.next()
            );
        }
        let now = micros(start.elapsed());
        receive(&mut host, &mut seats, &driver, now, linger(options.lag))?;
        for (player, note) in host.tick(now).map_err(|e| failed(e.to_string()))? {
            if let Note::Input { refused, .. } = note {
                eprintln!("{player}: {refused}");
            }
        }
        for seat in &mut seats {
            if host.players().any(|p| p == seat.player)
                && let Err(e) = host.send(seat.player, &mut seat.connection)
            {
                eprintln!("{}: {e}", seat.player);
            }
        }
        pump(&mut seats, micros(start.elapsed()));
    }
    // No call is answered after the last tick: its input would come after the end of the replay.
    // Each call that waits hears that the run ended.
    drop(calls);
    settle(&mut host, &mut seats, &driver, options.lag, start, tick)?;
    drop(seats);
    let (replay, arena) = host.finish().map_err(|e| failed(e.to_string()))?;
    let state = arena.world().hash().map_err(|e| failed(e.to_string()))?;
    if let Some(out) = &options.out {
        write(out, &replay)?;
        println!(
            "the replay of ticks {} to {} is in {}",
            replay.first(),
            replay.last(),
            out.display()
        );
    }
    // The replay may keep only the last ticks, so its first one isn't always 0.
    println!(
        "stopped after {} ticks, with the state hash {state:016x}",
        replay.last()
    );
    Ok(DONE)
}

/// Binds the server's socket and prints how to join `what`: for the run of a project, the
/// `kepler play` of its `folder`, since only that reads the project's snapshots.
fn listen(options: &Options, what: &str, folder: Option<&Path>) -> Result<Listener, Failure> {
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
    if let Some(folder) = folder {
        println!(
            "join with: kepler play {} --join https://127.0.0.1:{port} --cert-hash {hash}",
            folder.display()
        );
        return Ok(listener);
    }
    println!("join with: kepler-player --join https://127.0.0.1:{port} --cert-hash {hash}");
    let here = SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port);
    println!(
        "or in a browser here, with `node apps/player/web/run.mjs`: {}",
        page_url(false, here, &hash)
    );
    if let Some(lan) = lan {
        match lan {
            Some(lan) => println!(
                "or in a browser on another device, with `node apps/player/web/run.mjs --lan`: {}",
                page_url(true, SocketAddr::new(lan, port), &hash)
            ),
            None => println!(
                "or in a browser on another device, with `node apps/player/web/run.mjs --lan`: \
                 https://<this machine>:{PAGE_PORT}/?join=https://<this machine>:{port}&hash={hash}"
            ),
        }
    }

    Ok(listener)
}

/// Starts the hub of the project on a thread of its own, with this run as its stage. Its calls
/// wait until the loop answers them.
fn start_hub(options: &HubOptions) -> Result<Calls<Host<Arena, Driver>>, Failure> {
    let failed = |why: String| Failure(crate::play::FAILED, why);
    let project = find_project(options.project.clone()).map_err(|e| failed(e.to_string()))?;
    let limits = Limits {
        by_address: !options.shared_address,
        ..Limits::default()
    };
    let playtests = player::playtests().map_err(failed)?;
    let found = Server::start(&project, limits, Some(playtests)).map_err(failed)?;
    let Found::Here(mut server) = found else {
        let why = "a hub of this project runs already. Stop it, so that this one can host arena";
        return Err(failed(why.into()));
    };
    let outside = match &options.others {
        Some((address, certificate, key)) => {
            let others = Others {
                address: *address,
                certificate: certificate.clone(),
                key: key.clone(),
            };
            Some(server.let_others_in(&others).map_err(failed)?)
        }
        None => None,
    };
    server.answer_looks(audit::answer);
    let (desk, calls) = stage::desk();
    server.play_on(Box::new(desk));
    println!(
        "the hub listens on {}, and its player sessions drive the goblins",
        server.address()
    );
    if let Some((address, fingerprint)) = outside {
        println!("other machines reach the hub on {address}, with the fingerprint {fingerprint}");
    }
    thread::Builder::new()
        .name("hub".into())
        .spawn(move || {
            // The hub ends with the process. A session's lease ends with it too.
            if let Err(e) = server.run() {
                eprintln!("the hub stopped: {e}");
            }
        })
        .map_err(|e| failed(e.to_string()))?;
    Ok(calls)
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

/// After the last tick, lets what is on its way through the simulated network arrive, and sends
/// the last snapshot again, once a tick, to each player that hasn't kept it yet. Without this, a
/// player would never see the last tick: it would still be on its way when the server closes.
/// Without lag only refused players wait, until their socket sent the refusal: dropping the seat
/// would close it at once. Gives up after `linger`.
fn settle<R: Rules<Input>>(
    host: &mut Host<Arena, R>,
    seats: &mut Vec<Seat>,
    driver: &Driver,
    lag: Lag,
    start: Instant,
    tick: Duration,
) -> Result<(), Failure> {
    let linger = linger(lag);
    let last = host.next();
    let deadline = Instant::now() + linger;
    let mut again = Instant::now() + tick;
    loop {
        receive(host, seats, driver, micros(start.elapsed()), linger)?;
        let behind = |player| !lag.is_none() && host.acked(player).is_none_or(|kept| kept < last);
        let waits = host.players().any(behind);
        let refusing = seats.iter().any(|seat| seat.refused.is_some());
        if !waits && !refusing && next_out(seats, start).is_none() {
            return Ok(());
        }
        let now = Instant::now();
        if now >= deadline {
            if waits {
                eprintln!("not every player kept the last tick, {last}");
            }
            return Ok(());
        }
        if now >= again {
            again = now + tick;
            for seat in seats.iter_mut() {
                if behind(seat.player)
                    && host.players().any(|p| p == seat.player)
                    && let Err(e) = host.send(seat.player, &mut seat.connection)
                {
                    eprintln!("{}: {e}", seat.player);
                }
            }
        }
        pump(seats, micros(start.elapsed()));
        let wake = next_out(seats, start).map_or(again, |out| out.min(again));
        // Not past the next tick: what a player sends back comes only when the server looks.
        std::thread::sleep(wake.min(deadline).saturating_duration_since(Instant::now()));
    }
}

/// Reads what each player sent. Forgets those that left or were refused, and hands the hero on.
/// The seat of a refused player stays, for at most `linger`, until the refusal reached its socket
/// and the socket sent it: dropping the connection closes it at once.
fn receive<R: Rules<Input>>(
    host: &mut Host<Arena, R>,
    seats: &mut Vec<Seat>,
    driver: &Driver,
    now: u64,
    linger: Duration,
) -> Result<(), Failure> {
    let mut gone = vec![];
    let mut refused = vec![];
    let mut told = vec![];
    // Players that drive the hero now, since the one that drove plays a goblin.
    let mut handed = vec![];
    for seat in seats.iter_mut() {
        seat.connection.pump(now);
        if let Some(until) = seat.refused {
            // Not as soon as the refusal reached the socket: closing it drops what the socket
            // hasn't written yet, and the player would never learn why. Once the peer
            // acknowledged the ordered stream, the refusal arrived.
            let socket = seat.connection.inner();
            let crossed = seat.connection.next_out().is_none();
            if crossed {
                // The refusal is the socket's now, the last it sends on the ordered stream.
                socket.finish_ordered();
            }
            if (crossed && socket.ordered_sent()) || socket.is_closed() || Instant::now() >= until {
                told.push(seat.player);
            }
            continue;
        }
        if seat.connection.inner().is_closed() {
            gone.push(seat.player);
            continue;
        }
        let notes = host
            .receive(seat.player, &mut seat.connection, now)
            .map_err(|e| wrong(e.to_string()))?;
        for note in notes {
            match note {
                Note::Joined => {
                    let drives = driver.hero.get().is_none();
                    if drives {
                        driver.hero.set(Some(seat.player));
                    }
                    // Both, so that it sends no inputs the rules refuse. The first snapshot can
                    // come before either: the player waits for the word, not for the snapshot.
                    let (does, word) = if drives {
                        ("drives the hero", DRIVE)
                    } else {
                        ("watches", WATCH)
                    };
                    if let Err(e) =
                        host.send_reliable(seat.player, &mut seat.connection, word.to_vec())
                    {
                        eprintln!("{}: {e}", seat.player);
                    }
                    println!(
                        "{} joined from {}, and {does}",
                        seat.player,
                        seat.connection.inner().remote_address()
                    );
                }
                Note::Refused(refusal) => {
                    eprintln!("{} was refused: {refusal:?}", seat.player);
                    gone.push(seat.player);
                    refused.push(seat.player);
                }
                Note::Reliable(bytes) => ask(host, driver, seat, &bytes),
                Note::Input { refused, .. } => eprintln!("{}: {refused}", seat.player),
                Note::Dropped(e) => eprintln!("{}: {e}", seat.player),
                Note::Queued { at, .. } => driver.queued(seat.player, at),
            }
        }
    }
    seats.retain(|seat| !told.contains(&seat.player));
    for (player, name) in driver.due(host.next()) {
        if let Some(seat) = seats.iter_mut().find(|seat| seat.player == player)
            && let Some(next) = play(host, driver, seat, &name)?
        {
            handed.push(next);
        }
    }
    for next in handed {
        tell_drives(host, seats, next);
    }
    for player in gone {
        let joined = host.players().any(|p| p == player);
        let drove = leave(host, driver, player)?;
        match seats.iter_mut().find(|seat| seat.player == player) {
            Some(seat) if refused.contains(&player) => {
                seat.refused = Some(Instant::now() + linger);
            }
            _ => seats.retain(|seat| seat.player != player),
        }
        if joined {
            println!("{player} left");
        }
        if drove && let Some(next) = driver.hero.get() {
            tell_drives(host, seats, next);
        }
    }
    Ok(())
}

fn tell_drives<R: Rules<Input>>(host: &Host<Arena, R>, seats: &mut [Seat], next: Player) {
    println!("{next} drives the hero now");
    if let Some(seat) = seats.iter_mut().find(|seat| seat.player == next)
        && let Err(e) = host.send_reliable(next, &mut seat.connection, DRIVE.to_vec())
    {
        eprintln!("{next}: {e}");
    }
}

/// A player asked to play a goblin, with [`PLAY`] and its name. The switch waits in the driver
/// until the player's inputs that wait have run, see [`play`]. Anything else that a player sends
/// reliably is ignored.
fn ask<R: Rules<Input>>(host: &Host<Arena, R>, driver: &Driver, seat: &mut Seat, bytes: &[u8]) {
    let Some(name) = std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| text.strip_prefix(PLAY))
    else {
        return;
    };
    let is_player = host
        .game()
        .actors()
        .find(|actor| actor.name == Some(name))
        .map(|actor| actor.is_player);
    let why = match is_player {
        None => format!("arena has no {name}"),
        Some(true) => format!("{name} is the hero: the first player drives it"),
        Some(false) => {
            driver
                .asked
                .borrow_mut()
                .insert(seat.player, name.to_owned());
            return;
        }
    };
    refuse(host, seat, name, &why);
}

fn refuse<R: Rules<Input>>(host: &Host<Arena, R>, seat: &mut Seat, name: &str, why: &str) {
    let player = seat.player;
    let answer = format!("{NOT}{why}").into_bytes();
    if let Err(e) = host.send_reliable(player, &mut seat.connection, answer) {
        eprintln!("{player}: {e}");
    }
    eprintln!("{player} can't play {name}: {why}");
}

/// The player plays the goblin it asked for, unless another player does. If it drove the hero, the
/// hero stops and the next player drives it: that one is returned.
fn play<R: Rules<Input>>(
    host: &mut Host<Arena, R>,
    driver: &Driver,
    seat: &mut Seat,
    name: &str,
) -> Result<Option<Player>, Failure> {
    let player = seat.player;
    let taken = driver
        .goblins
        .borrow()
        .iter()
        .any(|(other, goblin)| *other != player && goblin == name);
    if taken {
        refuse(host, seat, name, &format!("another player plays {name}"));
        return Ok(None);
    }
    let answer = format!("{PLAY}{name}").into_bytes();
    if let Err(e) = host.send_reliable(player, &mut seat.connection, answer) {
        eprintln!("{player}: {e}");
    }
    driver.goblins.borrow_mut().insert(player, name.to_owned());
    println!("{player} plays {name}");
    if driver.hero.get() != Some(player) {
        return Ok(None);
    }
    host.input(Input::Move([0.0; 2]))
        .map_err(|e| wrong(e.to_string()))?;
    driver.hero.set(driver.next_hero(host.players()));
    Ok(driver.hero.get())
}

/// Forgets a player. If it drove, the hero stops, as if its keys were let go: they can't be any
/// more. The next player drives then, if there is one. Says whether the player drove.
fn leave<R: Rules<Input>>(
    host: &mut Host<Arena, R>,
    driver: &Driver,
    player: Player,
) -> Result<bool, Failure> {
    host.disconnect(player);
    driver.forget(player);
    if driver.hero.get() != Some(player) {
        return Ok(false);
    }
    host.input(Input::Move([0.0; 2]))
        .map_err(|e| wrong(e.to_string()))?;
    driver.hero.set(driver.next_hero(host.players()));
    Ok(true)
}

fn micros(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX)
}

/// The web player's page that joins the server at `server`. For another device, `lan`, the page
/// comes over HTTPS from the same machine: a browser gives WebTransport only to a secure page, and
/// `http://` is secure only on `localhost`.
fn page_url(lan: bool, server: SocketAddr, hash: &str) -> String {
    let page = if lan {
        format!("https://{}:{PAGE_PORT}", server.ip())
    } else {
        format!("http://localhost:{PAGE_PORT}")
    };
    format!("{page}/?join=https://{server}&hash={hash}")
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
        parse(&mut parser).map_err(|Failure(_, why)| why)
    }

    /// A player refused on the last tick of a run without lag: the server waits until its socket
    /// sent the refusal, instead of closing the seat with the rest.
    #[test]
    fn a_refusal_on_the_last_tick_is_sent_before_the_server_stops() {
        use kepler_wire::{Channel, Transport, socket};

        let documents = Documents::built_in().unwrap();
        let driver = Driver::default();
        let mut host = Host::with_rules(
            documents.start(SEED).unwrap(),
            documents.header(SEED).unwrap(),
            Config::DEFAULT,
            driver.clone(),
        )
        .unwrap();
        let mut listener = Listener::bind(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let url = format!("https://127.0.0.1:{port}");
        let mut client = socket::connect(&url, listener.certificate_hash()).unwrap();
        let connection = listener.wait_accept(Duration::from_secs(10)).unwrap();

        let start = Instant::now();
        let clock = Box::new(move || micros(start.elapsed()));
        let mut connection = Lagged::new(connection, Lag::default(), SEED, clock);
        // As `receive` leaves the seat of a player that the host just refused.
        let why = vec![7; 1 << 20];
        connection.send(Channel::Ordered, why.clone()).unwrap();
        let player = host.connect();
        let mut seats = vec![Seat {
            player,
            connection,
            refused: Some(Instant::now() + linger(Lag::default())),
        }];

        let tick = Duration::from_millis(16);
        settle(&mut host, &mut seats, &driver, Lag::default(), start, tick).unwrap();
        assert!(seats.is_empty(), "the refused seat is still there");
        // Only now does the server close.
        drop(seats);

        let end = Instant::now() + Duration::from_secs(10);
        while !client.is_closed() {
            assert!(Instant::now() < end, "the server never closed");
            client.wait(Duration::from_millis(10));
        }
        let arrived: Vec<_> = std::iter::from_fn(|| client.receive()).collect();
        assert_eq!(arrived.len(), 1, "the refusal was lost");
        assert!(arrived[0].bytes == why, "{} bytes", arrived[0].bytes.len());
    }

    #[test]
    fn the_hero_takes_keys_and_a_goblin_its_decisions_and_words() {
        let driver = Driver::default();
        let (hero, goblin, other) = (Player(0), Player(1), Player(2));
        driver.hero.set(Some(hero));
        driver
            .goblins
            .borrow_mut()
            .insert(goblin, "goblin-1".into());
        let decide = |character: &str| Input::Decide {
            character: character.into(),
            decision: kepler_arena::Decision::Stand,
        };
        let say = |character: &str| Input::Say {
            character: character.into(),
            words: "Halt".into(),
        };
        for keys in [
            Input::Move([1.0, 0.0]),
            Input::Press("Fire".into()),
            Input::Restart,
        ] {
            assert!(driver.allows(hero, &keys));
            assert!(!driver.allows(goblin, &keys));
            assert!(!driver.allows(other, &keys));
        }
        assert!(driver.allows(goblin, &decide("goblin-1")));
        assert!(driver.allows(goblin, &say("goblin-1")));
        assert!(!driver.allows(goblin, &decide("goblin-2")));
        assert!(!driver.allows(goblin, &say("goblin-2")));
        assert!(!driver.allows(hero, &decide("goblin-1")));
        assert!(!driver.allows(other, &say("goblin-1")));
        // The next to drive the hero plays no goblin.
        assert_eq!(driver.next_hero([goblin, other].into_iter()), Some(other));
        assert_eq!(driver.next_hero([goblin].into_iter()), None);
    }

    #[test]
    fn options_have_defaults_and_limits() {
        assert_eq!(parsed(&[]).unwrap(), Some(Options::default()));
        assert_eq!(parsed(&["--help"]).unwrap(), None);
        let options = parsed(&[
            "games/arena",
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
                folder: Some("games/arena".into()),
                port: 0,
                lan: true,
                tick_rate: 30,
                players: 2,
                ticks: Some(5),
                out: Some("run.replay".into()),
                keep: 0,
                lag: Lag::default(),
                hub: None,
            }
        );
        let options = parsed(&["--lag", "150", "--loss", "5"]).unwrap().unwrap();
        assert_eq!(
            options.lag,
            Lag {
                millis: 150,
                loss: 5
            }
        );
        let said = parsed(&["--lag", "10001"]).unwrap_err();
        assert_eq!(said, "--lag takes 0 to 10000 milliseconds");
        let said = parsed(&["--loss", "101"]).unwrap_err();
        assert_eq!(said, "--loss takes 0 to 100 percent");
        assert!(parsed(&["--lag", "-1"]).is_err());
        let said = parsed(&["--tick-rate", "0"]).unwrap_err();
        assert_eq!(said, "--tick-rate takes 1 to 1000 ticks a second");
        let said = parsed(&["--players", "65"]).unwrap_err();
        assert_eq!(said, "--players takes 1 to 64");
        assert!(parsed(&["a", "b"]).is_err());

        let options = parsed(&["--hub", "--project", "p"]).unwrap().unwrap();
        let hub = HubOptions {
            project: Some("p".into()),
            ..HubOptions::default()
        };
        assert_eq!(options.hub, Some(hub));
        let tls = [
            "--listen",
            "0.0.0.0:7000",
            "--cert",
            "c.pem",
            "--key",
            "k.pem",
        ];
        let options = parsed(&[&["--hub", "--shared-address"], &tls[..]].concat());
        let hub = options.unwrap().unwrap().hub.unwrap();
        assert!(hub.shared_address);
        let others = (
            "0.0.0.0:7000".parse().unwrap(),
            "c.pem".into(),
            "k.pem".into(),
        );
        assert_eq!(hub.others, Some(others));
        let said = parsed(&["--project", "p"]).unwrap_err();
        assert_eq!(said, "--project belongs to the hub: add --hub");
        assert!(
            parsed(&["--hub", "--listen", "0.0.0.0:1"])
                .unwrap_err()
                .contains("TLS")
        );
        let said = parsed(&["--hub", "--shared-address"]).unwrap_err();
        assert!(said.contains("Use it with --listen"), "{said}");
        assert!(parsed(&["--port", "x"]).is_err());
    }

    #[test]
    fn a_player_switches_once_its_inputs_that_wait_have_run() {
        let driver = Driver::default();
        let (hero, goblin) = (Player(0), Player(1));
        driver.hero.set(Some(hero));
        driver
            .goblins
            .borrow_mut()
            .insert(goblin, "goblin-1".into());
        // The hero's player sent a step for tick 10, then asks for goblin-2. The goblin's player
        // sent a decision for tick 12, then asks for goblin-3.
        driver.queued(hero, 10);
        driver.queued(goblin, 12);
        driver.asked.borrow_mut().insert(hero, "goblin-2".into());
        driver.asked.borrow_mut().insert(goblin, "goblin-3".into());
        // Meanwhile, neither sends anything more.
        assert!(!driver.allows(hero, &Input::Move([1.0, 0.0])));
        let decide = Input::Decide {
            character: "goblin-1".into(),
            decision: kepler_arena::Decision::Stand,
        };
        assert!(!driver.allows(goblin, &decide));
        assert!(driver.due(10).is_empty(), "the step for tick 10 runs next");
        assert_eq!(driver.due(11), [(hero, "goblin-2".to_owned())]);
        assert!(driver.due(12).is_empty());
        assert_eq!(driver.due(13), [(goblin, "goblin-3".to_owned())]);
        assert!(driver.asked.borrow().is_empty());
        // A player with nothing that waits switches at once.
        driver
            .asked
            .borrow_mut()
            .insert(Player(2), "goblin-4".into());
        assert_eq!(driver.due(0), [(Player(2), "goblin-4".to_owned())]);
        driver.forget(goblin);
        assert!(driver.goblins.borrow().is_empty() && !driver.waits.borrow().contains_key(&goblin));
    }

    #[test]
    fn only_the_driver_moves_the_hero() {
        let driver = Driver::default();
        let walk = Input::Move([0.0, 1.0]);
        assert!(!driver.allows(Player(0), &walk), "nobody drives yet");
        driver.hero.set(Some(Player(1)));
        assert!(driver.allows(Player(1), &walk));
        assert!(driver.allows(Player(1), &Input::Press("Fire".into())));
        assert!(driver.allows(Player(1), &Input::Restart));
        assert!(!driver.allows(Player(0), &walk));
        let say = Input::Say {
            character: "goblin-1".into(),
            words: "hi".into(),
        };
        assert!(!driver.allows(Player(1), &say));
    }

    #[test]
    fn the_hero_stops_when_its_driver_leaves() {
        let documents = documents(None).unwrap();
        let driver = Driver::default();
        let header = documents.header(SEED).unwrap();
        let start = documents.start(SEED).unwrap();
        let mut host = Host::with_rules(start, header, Config::DEFAULT, driver.clone()).unwrap();
        let hero = |host: &Host<Arena, Driver>| {
            let arena = host.game();
            let hero = arena.actors().find(|actor| actor.is_player).unwrap();
            hero.position.unwrap()
        };
        let run = |host: &mut Host<Arena, Driver>, ticks: u64| {
            for _ in 0..ticks {
                let now = host.next() * u64::from(Config::DEFAULT.tick_micros);
                assert!(host.tick(now).unwrap().is_empty());
            }
        };
        let (driving, watching) = (host.connect(), host.connect());
        driver.hero.set(Some(driving));
        let at_first = hero(&host);
        // As if the driver held a key down: the hero walks the same.
        host.input(Input::Move([0.0, 1.0])).unwrap();
        run(&mut host, 10);
        assert_ne!(hero(&host), at_first, "the hero walks");

        assert!(!leave(&mut host, &driver, watching).unwrap(), "it watched");
        assert_eq!(driver.hero.get(), Some(driving));
        assert!(leave(&mut host, &driver, driving).unwrap());
        run(&mut host, 1);
        let stopped = hero(&host);
        run(&mut host, 10);
        assert_eq!(hero(&host), stopped, "nobody drives, so the hero stands");

        let (replay, _) = host.finish().unwrap();
        let last = replay.inputs.last().unwrap();
        assert_eq!((last.tick, &last.input), (10, &Input::Move([0.0; 2])));
    }

    #[test]
    fn a_folder_without_entities_isnt_a_game() {
        let Err(Failure(_, why)) = documents(Some(Path::new("/nowhere/at/all"))) else {
            panic!("a game from nothing");
        };
        assert_eq!(
            why,
            "/nowhere/at/all has no entities/, so it isn't a game folder of arena"
        );
        assert!(documents(None).is_ok());
        let arena = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../games/arena");
        assert!(documents(Some(&arena)).is_ok());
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
    fn the_page_joins_the_server_over_https_from_another_device() {
        let here = SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 4433);
        assert_eq!(
            page_url(false, here, "ab12"),
            "http://localhost:8114/?join=https://127.0.0.1:4433&hash=ab12"
        );
        let lan = SocketAddr::new(Ipv4Addr::new(192, 168, 1, 20).into(), 5000);
        assert_eq!(
            page_url(true, lan, "ab12"),
            "https://192.168.1.20:8114/?join=https://192.168.1.20:5000&hash=ab12"
        );
    }

    #[test]
    fn a_hash_is_lowercase_hex() {
        assert_eq!(hex(&[0, 0xab, 0x10]), "00ab10");
        assert_eq!(micros(Duration::from_millis(3)), 3_000);
    }
}
