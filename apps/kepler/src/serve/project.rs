//! `kepler serve-game <project>`: runs any project through `kepler-runtime` for players on the
//! wire. The project's roles say who may send which actions: [`Seats`] gives them in the order that
//! players ask for a seat.
//!
//! A player asks reliably with [`TAKE`] and `person` or `agent`. The server answers with [`SEAT`],
//! the player's number in the runtime's [`Actions`] and the role's name, such as `seat 0 pilot`, or
//! with [`WATCH`] if no role takes it. Until it asks, a player watches. A seat with a role reaches
//! the run as an input, so that its replay gives the same seats. A player who leaves gives theirs
//! back the same way, and the next to ask may take it.
//!
//! A player sends its actions when they change. The runtime forgets them after each tick, so the
//! server gives the run again, before each tick, the last actions of each player that still plays.
//! Those go in the replay too. So each change counts, however late it comes: see [`Config::holds`].

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

use kepler_replay::Game;
use kepler_runtime::{Input, Seat as Given, Seats, Taker};
use kepler_server::{Config, Host, Note, Player, Rules};

use super::{Options, Pace, SEED, Seat, linger, listen, micros, next_out, pump, stop_on_signal};
use crate::{
    games::Start,
    lag::Lagged,
    play::{DONE, FAILED, Failure, write, wrong},
    project::{Folder, Run},
};

/// What a player sends reliably to take a seat, followed by `person` or `agent`.
pub const TAKE: &str = "take ";
/// What the server answers, followed by the player's number and its role: `seat 0 pilot`. The
/// role is empty in a project without roles, where everybody plays: see [`Seats::plays`].
pub const SEAT: &str = "seat ";
/// What the server answers when no role takes the player.
pub const WATCH: &str = "watch";

/// A player sends its actions once, when they change, so a change is never refused for its tick.
const CONFIG: Config = Config {
    holds: true,
    ..Config::DEFAULT
};

/// The project's roles, and the runtime's player of each player on the wire that took a seat.
#[derive(Clone)]
struct Seating {
    seats: Rc<RefCell<Seats>>,
    players: Rc<RefCell<BTreeMap<Player, u32>>>,
    /// The runtime's players that left, whose role the world still has. See [`give_back`].
    left: Rc<RefCell<BTreeSet<u32>>>,
}

impl Seating {
    fn new(seats: Seats) -> Self {
        Self {
            seats: Rc::new(RefCell::new(seats)),
            players: Rc::default(),
            left: Rc::default(),
        }
    }

    /// The answer to what a player sent reliably: a seat for [`TAKE`], the same answer if it asked
    /// already. `None` for anything else, and for a player that watches. With it, the seat to give
    /// the run, the first time a role takes the player.
    ///
    /// Each join takes one of the runtime's players, also one that watches, so a player on the
    /// wire joins once: asking again never takes another.
    fn take(&self, player: Player, bytes: &[u8]) -> (Option<String>, Option<Input>) {
        let taker = std::str::from_utf8(bytes)
            .ok()
            .and_then(|text| text.strip_prefix(TAKE));
        let taker = match taker {
            Some("person") => Taker::Person,
            Some("agent") => Taker::Agent,
            _ => return (None, None),
        };
        let mut seats = self.seats.borrow_mut();
        let mut players = self.players.borrow_mut();
        if let Some(number) = players.get(&player) {
            let answer = seats
                .plays(*number)
                .map(|role| format!("{SEAT}{number} {role}"));
            return (answer, None);
        }
        let (number, _) = seats.join(taker);
        players.insert(player, number);
        let Some(role) = seats.plays(number) else {
            return (None, None);
        };
        self.left.borrow_mut().remove(&number);
        let given = Input::Seat(Given {
            seat: number,
            role: seats.role(number).map(str::to_owned),
        });
        (Some(format!("{SEAT}{number} {role}")), Some(given))
    }

    /// The player on the wire left: its actions are no longer held, and its seat is free.
    fn leave(&self, player: Player) {
        let Some(number) = self.players.borrow_mut().remove(&player) else {
            return;
        };
        let mut seats = self.seats.borrow_mut();
        if seats.plays(number).is_some() {
            self.left.borrow_mut().insert(number);
        }
        seats.leave(number);
    }

    /// The runtime's players that play.
    fn playing(&self) -> Vec<u32> {
        let (players, seats) = (self.players.borrow(), self.seats.borrow());
        let numbers = players.values().copied();
        numbers.filter(|n| seats.plays(*n).is_some()).collect()
    }
}

impl Rules<Input> for Seating {
    /// Only a player with a seat, for its own number, and only actions of its role. Never a seat:
    /// only the server gives those.
    fn allows(&self, player: Player, input: &Input) -> bool {
        let Input::Actions(actions) = input else {
            return false;
        };
        let Some(number) = self.players.borrow().get(&player).copied() else {
            return false;
        };
        self.seats.borrow().allows(number, actions)
    }
}

/// Takes the role from the players that left, in the world too. Before the server hears who leaves
/// next: a tick has run since these did, so that their entity got the release of what they held.
fn give_back(host: &mut Host<Run, Seating>, seating: &Seating) -> Result<(), Failure> {
    for seat in seating.left.take() {
        let none = Input::Seat(Given { seat, role: None });
        host.input(none).map_err(|e| wrong(e.to_string()))?;
    }
    Ok(())
}

/// Gives the run, for its next tick, the last actions of each player that still plays: the runtime
/// forgets them after each tick, and a player sends them only when they change. Those it sends for
/// the tick come after, and replace them. Actions that are all 0 are as none, so a player that let go
/// of its keys adds nothing to the replay.
fn hold(host: &mut Host<Run, Seating>, seating: &Seating) -> Result<(), Failure> {
    let playing = seating.playing();
    let held: Vec<Input> = host
        .game()
        .held()
        .filter(|actions| playing.contains(&actions.player))
        .filter(|actions| actions.values.values().any(|value| *value != 0.0))
        .map(|actions| actions.clone().into())
        .collect();
    for input in held {
        host.input(input).map_err(|e| wrong(e.to_string()))?;
    }
    Ok(())
}

/// Serves `project`, which a player joins with the program `join`.
pub(super) fn serve(options: &Options, project: Folder, join: &str) -> Result<u8, Failure> {
    let failed = |why: String| Failure(FAILED, why);
    let seating = Seating::new(Seats::new(project.project()));
    let config = Config {
        tick_micros: 1_000_000 / options.tick_rate,
        most_players: options.players,
        keep: options.keep,
        ..CONFIG
    };
    let mut host = Host::with_rules(
        project.start(SEED)?,
        project.header(SEED)?,
        config,
        seating.clone(),
    )
    .map_err(|e| failed(e.to_string()))?;
    let mut listener = listen(options, &project.project().name, join)?;

    let stop = Arc::new(AtomicBool::new(false));
    stop_on_signal(&stop).map_err(|e| failed(e.to_string()))?;

    let tick = Duration::from_micros(config.tick_micros.into());
    let start = Instant::now();
    let mut pace = Pace::new(start, tick);
    let mut seats: Vec<Seat> = vec![];
    while options.ticks.is_none_or(|ticks| pace.done < ticks) && !stop.load(SeqCst) {
        let due = pace.due();
        loop {
            let wake = next_out(&seats, start).map_or(due, |out| out.min(due));
            let left = wake.saturating_duration_since(Instant::now());
            if let Some(connection) = listener.wait_accept(left) {
                let player = host.connect();
                let seed = SEED ^ u64::from(player.0);
                let clock = Box::new(move || micros(start.elapsed()));
                let connection = Lagged::new(connection, options.lag, seed, clock);
                seats.push(Seat { player, connection });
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
        give_back(&mut host, &seating)?;
        receive(&mut host, &mut seats, &seating, now)?;
        hold(&mut host, &seating)?;
        for (player, note) in host.tick(now).map_err(|e| failed(e.to_string()))? {
            if let Note::Input { refused, .. } = note {
                eprintln!("{player}: {refused}");
            }
        }
        if let Some(first) = host.game().failures().first() {
            return Err(failed(first.clone()));
        }
        send(&host, &mut seats);
        pump(&mut seats, micros(start.elapsed()));
    }
    settle(&mut host, &mut seats, &seating, options, start, tick)?;
    drop(seats);
    let (replay, run) = host.finish().map_err(|e| failed(e.to_string()))?;
    let state = run.world().hash().map_err(|e| failed(e.to_string()))?;
    if let Some(out) = &options.out {
        write(out, &replay)?;
        println!(
            "the replay of ticks {} to {} is in {}",
            replay.first(),
            replay.last(),
            out.display()
        );
    }
    println!(
        "stopped after {} ticks, with the state hash {state:016x}",
        replay.last()
    );
    Ok(DONE)
}

fn send(host: &Host<Run, Seating>, seats: &mut [Seat]) {
    for seat in seats {
        if host.players().any(|p| p == seat.player)
            && let Err(e) = host.send(seat.player, &mut seat.connection)
        {
            eprintln!("{}: {e}", seat.player);
        }
    }
}

/// After the last tick, sends the last snapshot again, once a tick, to each player that hasn't kept
/// it, while what is on its way through the simulated network arrives. Gives up after `linger`.
fn settle(
    host: &mut Host<Run, Seating>,
    seats: &mut Vec<Seat>,
    seating: &Seating,
    options: &Options,
    start: Instant,
    tick: Duration,
) -> Result<(), Failure> {
    let last = host.next();
    let deadline = Instant::now() + linger(options.lag);
    loop {
        receive(host, seats, seating, micros(start.elapsed()))?;
        let behind: Vec<Player> = host
            .players()
            .filter(|player| host.acked(*player).is_none_or(|kept| kept < last))
            .collect();
        // Without lag, a snapshot sent is on the socket already.
        let waits = !options.lag.is_none() && !behind.is_empty();
        if !waits && next_out(seats, start).is_none() || Instant::now() >= deadline {
            return Ok(());
        }
        for seat in seats.iter_mut().filter(|s| behind.contains(&s.player)) {
            if let Err(e) = host.send(seat.player, &mut seat.connection) {
                eprintln!("{}: {e}", seat.player);
            }
        }
        pump(seats, micros(start.elapsed()));
        let again = Instant::now() + tick;
        let wake = next_out(seats, start).map_or(again, |out| out.min(again));
        // Not past the next tick: what a player sends back comes only when the server looks.
        std::thread::sleep(wake.min(deadline).saturating_duration_since(Instant::now()));
    }
}

/// Reads what each player sent, answers those that ask for a seat, and forgets those that left.
fn receive(
    host: &mut Host<Run, Seating>,
    seats: &mut Vec<Seat>,
    seating: &Seating,
    now: u64,
) -> Result<(), Failure> {
    let mut gone = vec![];
    for seat in seats.iter_mut() {
        seat.connection.pump(now);
        if seat.connection.inner().is_closed() {
            gone.push(seat.player);
            continue;
        }
        let notes = host
            .receive(seat.player, &mut seat.connection, now)
            .map_err(|e| wrong(e.to_string()))?;
        for note in notes {
            match note {
                Note::Joined => println!(
                    "{} joined from {}",
                    seat.player,
                    seat.connection.inner().remote_address()
                ),
                Note::Refused(refusal) => {
                    eprintln!("{} was refused: {refusal:?}", seat.player);
                    gone.push(seat.player);
                }
                Note::Reliable(bytes) => {
                    let Ok(text) = std::str::from_utf8(&bytes) else {
                        continue;
                    };
                    if !text.starts_with(TAKE) {
                        continue;
                    }
                    let (answer, given) = seating.take(seat.player, &bytes);
                    let answer = answer.unwrap_or_else(|| WATCH.to_owned());
                    println!("{} takes {answer}", seat.player);
                    if let Some(given) = given {
                        host.input(given).map_err(|e| wrong(e.to_string()))?;
                    }
                    let bytes = answer.into_bytes();
                    if let Err(e) = host.send_reliable(seat.player, &mut seat.connection, bytes) {
                        eprintln!("{}: {e}", seat.player);
                    }
                }
                Note::Input { refused, .. } => eprintln!("{}: {refused}", seat.player),
                Note::Dropped(e) => eprintln!("{}: {e}", seat.player),
                Note::Queued { .. } => {}
            }
        }
    }
    for player in gone {
        let joined = host.players().any(|p| p == player);
        host.disconnect(player);
        seating.leave(player);
        seats.retain(|seat| seat.player != player);
        if joined {
            println!("{player} left");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_runtime::Actions;
    use std::path::Path;

    /// A server of native code gives the hashes of the wasm sandbox at each tick, with a seat
    /// and a player's presses, and the same replay header: the runtime can't tell them apart.
    #[test]
    fn native_code_serves_the_bits_of_the_sandbox() {
        let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let runtime = engine.join("crates/sim/runtime/tests/project");
        let project =
            std::env::temp_dir().join(format!("kepler-serve-native-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&project);
        copy_tree(&runtime, &project);
        let cooked = crate::project::cooked(
            &runtime.join("blocks/drift/systems/drift/Cargo.toml"),
            &std::env::temp_dir().join("kepler-serve-native-cook"),
            "drift",
        )
        .unwrap_or_else(|Failure(_, why)| panic!("{why}"));
        std::fs::write(project.join("blocks/drift/drift.wasm"), &cooked).unwrap();
        let hash = xxhash_rust::xxh3::xxh3_64(&cooked);
        let natives: crate::project::Natives = Box::leak(Box::new([(
            "drift",
            kepler_runtime_test_drift::SCRIPT,
            hash,
        )]));
        let sandbox = Folder::read(&project).unwrap_or_else(|Failure(_, why)| panic!("{why}"));
        let native = Folder::read_native(&project, natives)
            .unwrap_or_else(|Failure(_, why)| panic!("{why}"));
        assert_eq!(native.module("drift"), None);
        let served = |folder: &Folder| {
            let seating = Seating::new(Seats::new(folder.project()));
            let header = folder
                .header(SEED)
                .unwrap_or_else(|Failure(_, why)| panic!("{why}"));
            let run = folder
                .start(SEED)
                .unwrap_or_else(|Failure(_, why)| panic!("{why}"));
            let mut host = Host::with_rules(run, header, CONFIG, seating.clone()).unwrap();
            let (_, given) = seating.take(Player(1), b"take person");
            host.input(given.expect("a seat")).unwrap();
            let mut hashes = vec![];
            for tick in 0..3000_u32 {
                if tick % 7 == 0 {
                    host.input(Input::Actions(Actions {
                        player: 0,
                        values: BTreeMap::from([("Push".to_owned(), f64::from(tick % 5))]),
                    }))
                    .unwrap();
                }
                hold(&mut host, &seating).unwrap();
                host.tick(u64::from(tick + 1) * 16_667).unwrap();
                hashes.push(host.game().world().hash().unwrap());
            }
            assert!(
                host.game().failures().is_empty(),
                "{:?}",
                host.game().failures()
            );
            (header, hashes)
        };
        let (sandbox_header, sandbox_hashes) = served(&sandbox);
        let (native_header, native_hashes) = served(&native);
        assert_eq!(native_header, sandbox_header);
        assert_eq!(native_hashes, sandbox_hashes);
        std::fs::remove_dir_all(&project).unwrap();
    }

    /// A block with systems that the server didn't link can't be served.
    #[test]
    fn a_native_server_names_the_block_it_lacks() {
        let folder =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/sim/runtime/tests/project");
        let Err(Failure(_, said)) = Folder::read_native(&folder, &[]) else {
            panic!("a project read without its block's code");
        };
        assert!(said.starts_with("the block `drift` has systems"), "{said}");
        assert!(Folder::read_native(Path::new("/nowhere"), &[]).is_err());
    }

    /// Copies the folder `from` to `to`, all of it.
    fn copy_tree(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                copy_tree(&path, &to.join(entry.file_name()));
            } else {
                std::fs::copy(&path, to.join(entry.file_name())).unwrap();
            }
        }
    }

    fn still() -> Seating {
        Seating::new(Seats::new(&still_project()))
    }

    fn still_project() -> kepler_project::Project {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/still");
        let project = Folder::read(&folder).unwrap_or_else(|Failure(_, why)| panic!("{why}"));
        project.project().clone()
    }

    fn push(player: u32) -> Input {
        Input::Actions(Actions {
            player,
            values: BTreeMap::from([("Push".to_owned(), 1.0)]),
        })
    }

    fn hum(value: f64) -> Input {
        Input::Actions(Actions {
            player: 0,
            values: BTreeMap::from([("Hum".to_owned(), value)]),
        })
    }

    /// How often the entity that the pilot controls hummed.
    fn hums(folder: &Folder, run: &Run) -> serde_json::Value {
        let controlled = crate::project::controlled(folder.project(), "pilot", run.world());
        controlled[0]["attributes"]["Hums"].clone()
    }

    /// Without roles in the project, the server gives everybody a seat with an empty role, takes all
    /// their actions, holds them, and frees the number of one who leaves.
    #[test]
    fn everybody_plays_a_project_without_roles() {
        let mut project = still_project();
        project.roles.clear();
        let seating = Seating::new(Seats::new(&project));
        let given = Input::Seat(Given {
            seat: 0,
            role: None,
        });
        let answer = Some("seat 0 ".to_owned());
        let first = seating.take(Player(4), b"take person");
        assert_eq!(first, (answer.clone(), Some(given)));
        assert_eq!(seating.take(Player(4), b"take person"), (answer, None));
        let (second, _) = seating.take(Player(6), b"take agent");
        assert_eq!(second.as_deref(), Some("seat 1 "));
        assert!(seating.allows(Player(6), &push(1)));
        assert!(!seating.allows(Player(6), &push(0)));
        assert_eq!(seating.playing(), [0, 1]);
        let actions = crate::project::role_actions(&project, "");
        assert_eq!(actions, BTreeSet::from(["Push".to_owned()]));
        seating.leave(Player(4));
        assert!(!seating.allows(Player(4), &push(0)));
        assert_eq!(seating.left.take(), BTreeSet::from([0]));
    }

    /// The role of `seated` controls an entity that no `playerIndex` names. A seat reaches the run
    /// as an input, the server holds the pilot's one press until it lets go or leaves, and the
    /// replay of the run gives its hashes again.
    #[test]
    fn the_run_gets_the_seats_and_the_held_actions_and_its_replay_too() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/seated");
        let folder = Folder::read(&folder).unwrap_or_else(|Failure(_, why)| panic!("{why}"));
        let seating = Seating::new(Seats::new(folder.project()));
        let start = || {
            folder
                .start(SEED)
                .unwrap_or_else(|Failure(_, why)| panic!("{why}"))
        };
        let header = folder
            .header(SEED)
            .unwrap_or_else(|Failure(_, why)| panic!("{why}"));
        let mut host = Host::with_rules(start(), header, CONFIG, seating.clone()).unwrap();
        let mut now = 0;
        let mut ticks = |host: &mut Host<Run, Seating>, count: u32| {
            for _ in 0..count {
                hold(host, &seating).unwrap();
                now += 16_667;
                host.tick(now).unwrap();
                give_back(host, &seating).unwrap();
            }
        };
        // Before the seat, the press reaches no entity.
        host.input(hum(1.0)).unwrap();
        ticks(&mut host, 1);
        assert_eq!(hums(&folder, host.game()), 0.0);
        let pilot = Player(3);
        let (answer, given) = seating.take(pilot, b"take agent");
        assert_eq!(answer.as_deref(), Some("seat 0 pilot"));
        let given = given.expect("a new seat for the run");
        assert!(
            !seating.allows(pilot, &given),
            "only the server gives seats"
        );
        assert_eq!(seating.take(pilot, b"take agent").1, None, "given once");
        host.input(given).unwrap();
        // One press, held for 5 ticks.
        host.input(hum(1.0)).unwrap();
        ticks(&mut host, 5);
        assert_eq!(hums(&folder, host.game()), 5.0);
        host.input(hum(0.0)).unwrap();
        ticks(&mut host, 3);
        assert_eq!(hums(&folder, host.game()), 5.0, "let go");
        // A player that leaves holds nothing.
        host.input(hum(1.0)).unwrap();
        ticks(&mut host, 2);
        seating.leave(pilot);
        ticks(&mut host, 3);
        assert_eq!(hums(&folder, host.game()), 7.0);
        // Its seat is free, in the world too: nobody controls the thing.
        host.input(hum(1.0)).unwrap();
        ticks(&mut host, 1);
        assert_eq!(hums(&folder, host.game()), 7.0);
        // The next one takes it, without what was held before.
        let (answer, given) = seating.take(Player(4), b"take person");
        assert_eq!(answer.as_deref(), Some("seat 0 pilot"));
        host.input(given.unwrap()).unwrap();
        ticks(&mut host, 2);
        assert_eq!(hums(&folder, host.game()), 7.0);
        host.input(hum(1.0)).unwrap();
        ticks(&mut host, 1);
        assert_eq!(hums(&folder, host.game()), 8.0);
        // One that takes it as another leaves keeps it.
        seating.leave(Player(4));
        let (_, given) = seating.take(Player(5), b"take person");
        host.input(given.unwrap()).unwrap();
        ticks(&mut host, 2);
        host.input(hum(1.0)).unwrap();
        ticks(&mut host, 1);
        assert_eq!(hums(&folder, host.game()), 9.0);

        let (replay, run) = host.finish().unwrap();
        // The press before the seat at tick 0, one held for ticks 1 to 5, its release alone, then
        // one held for 2 ticks. This test gives a press before the server looks at what is held, so
        // the tick of a press has it twice.
        let given = |tick| {
            let inputs = replay.inputs_at(tick);
            inputs.filter(|i| matches!(i, Input::Actions(_))).count()
        };
        let counts: Vec<usize> = (0..14).map(given).collect();
        assert_eq!(counts, [1, 2, 1, 1, 1, 1, 1, 0, 0, 2, 1, 0, 0, 0]);
        let again = kepler_replay::play(&replay, start(), start).unwrap();
        assert_eq!(again.world().hash().unwrap(), run.world().hash().unwrap());
        assert_eq!(hums(&folder, &again), 9.0);
    }

    /// A stall of the network, longer than the window for late inputs, delays the changes of the
    /// keys. They still reach the run when they come, and the newest one wins.
    #[test]
    fn a_change_that_comes_too_late_still_counts() {
        use kepler_netsim::{Impairments, Network, Side};
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/seated");
        let folder = Folder::read(&folder).unwrap_or_else(|Failure(_, why)| panic!("{why}"));
        let seating = Seating::new(Seats::new(folder.project()));
        let start = || {
            folder
                .start(SEED)
                .unwrap_or_else(|Failure(_, why)| panic!("{why}"))
        };
        let header = folder
            .header(SEED)
            .unwrap_or_else(|Failure(_, why)| panic!("{why}"));
        let mut host = Host::with_rules(start(), header, CONFIG, seating.clone()).unwrap();
        let mut network = Network::symmetric(1, Impairments::NONE);
        let mut client = kepler_wire::Client::new();
        let pilot = host.connect();
        client.join(&mut network.endpoint(Side::B), 0).unwrap();
        host.receive(pilot, &mut network.endpoint(Side::A), 0)
            .unwrap();
        client.receive(&mut network.endpoint(Side::B), 0);
        host.input(seating.take(pilot, b"take agent").1.unwrap())
            .unwrap();
        // The client sends its changes, and the server ticks without them, then reads them.
        let mut late = |host: &mut Host<Run, Seating>, changes: &[(u64, f64)], ticks: u32| {
            for (tick, value) in changes {
                let bytes = serde_json::to_vec(&hum(*value)).unwrap();
                client.input(*tick, bytes).unwrap();
            }
            client.send(&mut network.endpoint(Side::B), 0).unwrap();
            let run = |host: &mut Host<Run, Seating>| {
                hold(host, &seating).unwrap();
                host.tick(0).unwrap();
            };
            (0..ticks).for_each(|_| run(host));
            host.receive(pilot, &mut network.endpoint(Side::A), 0)
                .unwrap();
            // The server tells the client what it has.
            run(host);
            host.send(pilot, &mut network.endpoint(Side::A)).unwrap();
            client.receive(&mut network.endpoint(Side::B), 0);
            hums(&folder, host.game())
        };
        let stall = u32::try_from(CONFIG.late).unwrap() + 10;
        // A press that is late: from its tick there on, the key is down.
        assert_eq!(late(&mut host, &[(1, 1.0)], stall), 1.0);
        // Its release is late too: the key stays down until then, and no longer.
        let down = f64::from(1 + stall);
        let next = host.next();
        assert_eq!(late(&mut host, &[(next, 0.0)], stall), down);
        assert_eq!(late(&mut host, &[], 5), down);
        // More changes at once than a tick takes: the last is a release.
        let next = host.next();
        let changes: Vec<_> = (0..=CONFIG.inputs_per_tick + 2)
            .map(|i| (next, if i % 2 == 0 { 1.0 } else { 0.0 }))
            .chain([(next, 0.0)])
            .collect();
        assert_eq!(late(&mut host, &changes, stall), down);
        assert_eq!(late(&mut host, &[], 5), down);

        let (replay, run) = host.finish().unwrap();
        let again = kepler_replay::play(&replay, start(), start).unwrap();
        assert_eq!(again.world().hash().unwrap(), run.world().hash().unwrap());
    }

    #[test]
    fn players_take_the_roles_of_the_project_in_the_order_they_ask() {
        let seating = still();
        let (a, b, c) = (Player(4), Player(7), Player(9));
        assert!(
            !seating.allows(a, &push(0)),
            "a player without a seat watches"
        );
        assert_eq!(
            seating.take(a, b"take agent").0.as_deref(),
            Some("seat 0 pilot")
        );
        assert_eq!(
            seating.take(a, b"take agent").0.as_deref(),
            Some("seat 0 pilot")
        );
        assert_eq!(
            seating.take(b, b"take person").0.as_deref(),
            Some("seat 1 watcher")
        );
        assert_eq!(seating.take(c, b"hello"), (None, None));
        assert_eq!(seating.take(c, b"take robot"), (None, None));

        assert!(seating.allows(a, &push(0)));
        assert!(!seating.allows(a, &push(1)), "only for its own number");
        assert!(
            !seating.allows(b, &push(1)),
            "the watcher's role sends no action"
        );
        assert!(!seating.allows(c, &push(2)));
    }

    #[test]
    fn a_player_that_watches_never_takes_another_number() {
        // Only people may watch: an agent finds no role once the pilot's seat is taken.
        let mut project = still_project();
        project.roles[1].agents = false;
        let seating = Seating::new(Seats::new(&project));
        let (pilot, asks, late) = (Player(1), Player(2), Player(3));
        assert_eq!(
            seating.take(pilot, b"take agent").0.as_deref(),
            Some("seat 0 pilot")
        );
        // No role left for an agent: it watches, however often it asks.
        for _ in 0..kepler_runtime::MAX_PLAYERS * 2 {
            assert_eq!(seating.take(asks, b"take agent"), (None, None));
        }
        assert_eq!(
            seating.take(late, b"take person").0.as_deref(),
            Some("seat 2 watcher"),
            "the one that watches took one number"
        );
    }
}
