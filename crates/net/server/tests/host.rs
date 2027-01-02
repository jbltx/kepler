//! The host's checks, one at a time, over a network with no impairment.

use kepler_netsim::{Channel, Impairments, Network, Side, Transport};
use kepler_replay::{Game, Header};
use kepler_server::{Config, Error, Host, Note, Player, Refused};
use kepler_testgame::{Input as Action, SEED, Toy};
use kepler_wire::{Client, ClientEvent, Refusal};

const TICK: u64 = 16_667;
const HEADER: Header = Header {
    build: 0,
    content: 0,
    scripts: 0,
    seed: SEED,
};

fn toy() -> Toy {
    Toy::new(SEED)
}

fn walk(x: i8) -> Vec<u8> {
    serde_json::to_vec(&Action::Move([x, 0])).unwrap()
}

struct Seat {
    network: Network,
    player: Player,
    client: Client,
}

impl Seat {
    /// Connects and joins: the hello arrives at once.
    fn join<R: kepler_server::Rules<Action>>(host: &mut Host<Toy, R>) -> (Self, Vec<Note>) {
        let mut network = Network::symmetric(1, Impairments::NONE);
        let player = host.connect();
        let mut client = Client::new();
        client.join(&mut network.endpoint(Side::B), 0).unwrap();
        let notes = host
            .receive(player, &mut network.endpoint(Side::A), 0)
            .unwrap();
        client.receive(&mut network.endpoint(Side::B), 0);
        let seat = Seat {
            network,
            player,
            client,
        };
        (seat, notes)
    }

    /// Sends inputs, which the host reads at once.
    fn send<R: kepler_server::Rules<Action>>(
        &mut self,
        host: &mut Host<Toy, R>,
        inputs: &[(u64, Vec<u8>)],
    ) -> Vec<Note> {
        for (tick, bytes) in inputs {
            self.client.input(*tick, bytes.clone()).unwrap();
        }
        self.client
            .send(&mut self.network.endpoint(Side::B), 0)
            .unwrap();
        host.receive(self.player, &mut self.network.endpoint(Side::A), 0)
            .unwrap()
    }
}

fn host(config: Config) -> Host<Toy> {
    Host::new(toy(), HEADER, config).unwrap()
}

fn run(host: &mut Host<Toy, impl kepler_server::Rules<Action>>, ticks: u64) {
    for _ in 0..ticks {
        let now = host.next() * TICK;
        assert!(host.tick(now).unwrap().is_empty());
    }
}

#[test]
fn an_input_goes_in_at_its_tick_or_late_within_the_window() {
    let mut host = host(Config {
        late: 2,
        early: 5,
        ..Config::DEFAULT
    });
    let (mut seat, notes) = Seat::join(&mut host);
    assert_eq!(notes, [Note::Joined]);
    run(&mut host, 10);
    assert_eq!(host.next(), 10);
    let notes = seat.send(
        &mut host,
        &[
            (7, walk(1)),
            (8, walk(0)),
            (10, walk(-1)),
            (15, walk(1)),
            (16, walk(1)),
        ],
    );
    assert_eq!(
        notes,
        [
            Note::Input {
                tick: 7,
                refused: Refused::TooLate { tick: 7, next: 10 }
            },
            Note::Queued { tick: 8, at: 10 },
            Note::Queued { tick: 10, at: 10 },
            Note::Queued { tick: 15, at: 15 },
            Note::Input {
                tick: 16,
                refused: Refused::TooEarly { tick: 16, next: 10 }
            },
        ]
    );
    run(&mut host, 7);
    let (replay, _) = host.finish().unwrap();
    let taken: Vec<u64> = replay.inputs.iter().map(|timed| timed.tick).collect();
    assert_eq!(taken, [10, 10, 15], "the late one went in at the next tick");
}

#[test]
fn a_player_gives_a_tick_only_so_many_inputs() {
    let mut host = host(Config {
        inputs_per_tick: 2,
        ..Config::DEFAULT
    });
    let (mut seat, _) = Seat::join(&mut host);
    let (mut other, _) = Seat::join(&mut host);
    let notes = seat.send(&mut host, &[(3, walk(1)), (3, walk(0)), (3, walk(-1))]);
    assert_eq!(
        notes[2],
        Note::Input {
            tick: 3,
            refused: Refused::TooMany { tick: 3 }
        }
    );
    // Another player's inputs count apart.
    let notes = other.send(&mut host, &[(3, walk(1))]);
    assert_eq!(notes, [Note::Queued { tick: 3, at: 3 }]);
}

/// Where inputs hold, the newest always counts: late, early or one too many.
#[test]
fn a_host_whose_inputs_hold_refuses_none_for_its_tick() {
    let mut host = host(Config {
        late: 2,
        early: 5,
        inputs_per_tick: 2,
        holds: true,
        ..Config::DEFAULT
    });
    let (mut seat, _) = Seat::join(&mut host);
    let (mut other, _) = Seat::join(&mut host);
    run(&mut host, 10);
    other.send(&mut host, &[(10, walk(1))]);
    let notes = seat.send(
        &mut host,
        &[(3, walk(1)), (4, walk(1)), (5, walk(-1)), (90, walk(0))],
    );
    assert_eq!(
        notes,
        [
            Note::Queued { tick: 3, at: 10 },
            Note::Queued { tick: 4, at: 10 },
            Note::Queued { tick: 5, at: 10 },
            Note::Queued { tick: 90, at: 15 },
        ]
    );
    other.send(&mut host, &[(10, walk(0))]);
    run(&mut host, 7);
    let (replay, _) = host.finish().unwrap();
    let taken: Vec<_> = (replay.inputs.iter())
        .map(|timed| (timed.tick, timed.input.clone()))
        .collect();
    assert_eq!(
        taken,
        [
            (10, Action::Move([1, 0])),
            (10, Action::Move([-1, 0])),
            (10, Action::Move([1, 0])),
            (10, Action::Move([0, 0])),
            (15, Action::Move([0, 0])),
        ],
        "the third took the place of the second, and the other player's stay"
    );
}

/// A client may name an earlier tick than in its last input. Its newest input still goes in last.
#[test]
fn a_host_whose_inputs_hold_keeps_the_order_of_each_player() {
    let mut host = host(Config {
        holds: true,
        ..Config::DEFAULT
    });
    let (mut seat, _) = Seat::join(&mut host);
    let (mut other, _) = Seat::join(&mut host);
    let notes = seat.send(&mut host, &[(10, walk(1)), (5, walk(0))]);
    assert_eq!(
        notes,
        [
            Note::Queued { tick: 10, at: 10 },
            Note::Queued { tick: 5, at: 10 }
        ]
    );
    // Another player's wait for their own ticks.
    let notes = other.send(&mut host, &[(4, walk(1))]);
    assert_eq!(notes, [Note::Queued { tick: 4, at: 4 }]);
    run(&mut host, 11);
    let (replay, _) = host.finish().unwrap();
    let last = replay.inputs.last().unwrap();
    assert_eq!((last.tick, &last.input), (10, &Action::Move([0, 0])));
}

#[test]
fn the_game_and_the_rules_refuse_what_they_dont_take() {
    let rules = |player: Player, input: &Action| player == Player(0) || *input != Action::Restart;
    let mut host = Host::with_rules(toy(), HEADER, Config::DEFAULT, rules).unwrap();
    let (mut zero, _) = Seat::join(&mut host);
    let (mut one, _) = Seat::join(&mut host);
    let restart = serde_json::to_vec(&Action::Restart).unwrap();
    assert_eq!(
        one.send(&mut host, &[(1, restart.clone())]),
        [Note::Input {
            tick: 1,
            refused: Refused::NotAllowed
        }]
    );
    assert_eq!(
        zero.send(&mut host, &[(1, restart)]),
        [Note::Queued { tick: 1, at: 1 }]
    );
    let notes = one.send(&mut host, &[(1, b"[1, 2]".to_vec())]);
    assert!(
        matches!(
            &notes[..],
            [Note::Input {
                tick: 1,
                refused: Refused::NotAnInput(_)
            }]
        ),
        "{notes:?}"
    );
    // The game refuses a walk longer than 1 at its tick, and takes the rest.
    one.send(&mut host, &[(1, walk(2)), (1, walk(1))]);
    run(&mut host, 1);
    let refused = host.tick(TICK).unwrap();
    assert_eq!(refused.len(), 1);
    let (
        player,
        Note::Input {
            tick: 1,
            refused: Refused::Game(why),
        },
    ) = &refused[0]
    else {
        panic!("{refused:?}")
    };
    assert_eq!(*player, Player(1));
    assert!(why.contains('2'), "{why}");
    let (replay, _) = host.finish().unwrap();
    assert_eq!(replay.inputs.len(), 2, "the restart and the slow walk");
}

#[test]
fn a_player_that_leaves_takes_its_inputs_along() {
    let mut host = host(Config::DEFAULT);
    let (mut seat, _) = Seat::join(&mut host);
    let (mut stays, _) = Seat::join(&mut host);
    seat.send(&mut host, &[(1, walk(1)), (2, walk(0))]);
    stays.send(&mut host, &[(2, walk(-1))]);
    host.disconnect(seat.player);
    assert_eq!(host.players().collect::<Vec<_>>(), [stays.player]);
    run(&mut host, 3);
    let (replay, _) = host.finish().unwrap();
    assert_eq!(replay.inputs.len(), 1);
    assert_eq!(replay.inputs[0].input, Action::Move([-1, 0]));
}

#[test]
fn the_hosts_own_input_goes_in_first_at_the_next_tick_and_is_recorded() {
    // Nobody may send anything, yet the host may.
    let nobody = |_: Player, _: &Action| false;
    let mut host = Host::with_rules(toy(), HEADER, Config::DEFAULT, nobody).unwrap();
    run(&mut host, 2);
    host.input(Action::Move([0, 1])).unwrap();
    assert!(host.input(Action::Move([2, 0])).is_err(), "too fast");
    run(&mut host, 1);
    let (replay, _) = host.finish().unwrap();
    assert_eq!(replay.inputs.len(), 1);
    assert_eq!(replay.inputs[0].tick, 2);
    assert_eq!(replay.inputs[0].input, Action::Move([0, 1]));
}

#[test]
fn a_late_client_gets_the_whole_snapshot_then_deltas() {
    let mut host = host(Config::DEFAULT);
    run(&mut host, 20);
    let (mut seat, _) = Seat::join(&mut host);
    assert_eq!(host.acked(seat.player), None);
    let mut world = toy();
    for round in 0..3 {
        host.send(seat.player, &mut seat.network.endpoint(Side::A))
            .unwrap();
        let link = &mut seat.network.endpoint(Side::B);
        let Some(ClientEvent::Snapshot(rebuilt)) = seat.client.receive(link, 0).pop() else {
            panic!("no snapshot")
        };
        assert_eq!(rebuilt.tick(), 20 + round);
        world.world_mut().load(rebuilt.snapshot()).unwrap();
        seat.client.keep(link, rebuilt).unwrap();
        host.receive(seat.player, &mut seat.network.endpoint(Side::A), 0)
            .unwrap();
        assert_eq!(host.acked(seat.player), Some(20 + round));
        assert_eq!(world.world().hash(), host.game().world().hash());
        run(&mut host, 1);
    }
}

#[test]
fn a_full_host_refuses_a_ninth_player() {
    let mut host = host(Config {
        most_players: 1,
        ..Config::DEFAULT
    });
    let (_, notes) = Seat::join(&mut host);
    assert_eq!(notes, [Note::Joined]);
    let (mut seat, notes) = Seat::join(&mut host);
    assert_eq!(notes, [Note::Refused(Refusal::Full)]);
    assert!(matches!(
        host.send(seat.player, &mut seat.network.endpoint(Side::A)),
        Err(Error::Wire(kepler_wire::Error::NotJoined))
    ));
    assert!(matches!(
        host.receive(Player(9), &mut seat.network.endpoint(Side::A), 0),
        Err(Error::Wire(kepler_wire::Error::NoPlayer(Player(9))))
    ));
}

#[test]
fn reliable_messages_go_both_ways_and_damage_is_dropped() {
    let mut host = host(Config::DEFAULT);
    let (mut seat, _) = Seat::join(&mut host);
    let link = &mut seat.network.endpoint(Side::B);
    seat.client.send_reliable(link, b"ready".to_vec()).unwrap();
    link.send(Channel::Datagram, vec![0xff]).unwrap();
    let notes = host
        .receive(seat.player, &mut seat.network.endpoint(Side::A), 0)
        .unwrap();
    assert!(
        matches!(&notes[..], [Note::Reliable(bytes), Note::Dropped(_)] if bytes == b"ready"),
        "{notes:?}"
    );
    host.send_reliable(
        seat.player,
        &mut seat.network.endpoint(Side::A),
        b"go".to_vec(),
    )
    .unwrap();
    let events = seat.client.receive(&mut seat.network.endpoint(Side::B), 0);
    assert!(matches!(&events[..], [ClientEvent::Reliable(bytes)] if bytes == b"go"));
}

#[test]
fn refusals_and_errors_say_what_happened() {
    let texts: Vec<String> = [
        Refused::NotAnInput("expected value".into()),
        Refused::NotAllowed,
        Refused::TooLate { tick: 1, next: 20 },
        Refused::TooEarly {
            tick: 900,
            next: 20,
        },
        Refused::TooMany { tick: 3 },
        Refused::Game("can't walk".into()),
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    assert_eq!(
        texts,
        [
            "not an input of this game: expected value",
            "an input that this player may not send",
            "an input for tick 1, too late for tick 20",
            "an input for tick 900, too early: the next is 20",
            "too many inputs for tick 3",
            "the game refused it: can't walk",
        ]
    );
    let errors: Vec<String> = [
        Error::from(kepler_wire::Error::NotJoined),
        Error::from(kepler_ecs::Error::NotASnapshot),
        Error::from(kepler_delta::Error::Damaged("short")),
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    assert_eq!(errors[0], "the wire: the client hasn't joined");
    assert!(errors[1].starts_with("the game: "), "{}", errors[1]);
    assert!(errors[2].starts_with("the snapshot: "), "{}", errors[2]);
    assert_eq!(Config::default(), Config::DEFAULT);
}

#[test]
fn a_client_that_joins_a_server_started_late_on_its_clock_finds_tick_zero() {
    // A monotonic clock starts wherever it starts: here 5 s, 300 ticks, before the first tick.
    const ORIGIN: u64 = 5_000_000;
    let mut host = host(Config::DEFAULT);
    let mut network = Network::symmetric(1, Impairments::NONE);
    let player = host.connect();
    let mut client = Client::new();
    client.join(&mut network.endpoint(Side::B), 0).unwrap();
    let notes = host
        .receive(player, &mut network.endpoint(Side::A), ORIGIN)
        .unwrap();
    assert_eq!(notes, [Note::Joined]);
    client.receive(&mut network.endpoint(Side::B), 0);
    let tick = client.clock().unwrap().server_tick(0);
    assert_eq!(tick, 0, "the host hasn't ticked yet");
    let mut seat = Seat {
        network,
        player,
        client,
    };
    let notes = seat.send(&mut host, &[(tick + 1, walk(1))]);
    assert_eq!(notes, [Note::Queued { tick: 1, at: 1 }]);
}

/// Runs `ticks` ticks, with the player's walk changing each seventh, and gives the replay.
fn walked(keep: u64, ticks: u64) -> kepler_replay::Replay<Action> {
    let mut host = host(Config {
        keep,
        ..Config::DEFAULT
    });
    let (mut seat, _) = Seat::join(&mut host);
    for tick in 0..ticks {
        if tick % 7 == 0 {
            let x = if tick % 14 == 0 { 1 } else { -1 };
            seat.send(&mut host, &[(tick, walk(x))]);
        }
        run(&mut host, 1);
    }
    host.finish().unwrap().0
}

#[test]
fn a_host_that_runs_long_keeps_only_the_newest_ticks_and_they_play_again() {
    let whole = walked(0, 600);
    assert_eq!((whole.first(), whole.hashes.len()), (0, 601));
    // A snapshot each 10 ticks. The newest one that is 80 ticks old is that of tick 520.
    let kept = walked(80, 600);
    assert_eq!((kept.first(), kept.last()), (520, 600));
    assert_eq!(kept.hashes, whole.hashes[520..]);
    assert!(kept.inputs.iter().all(|timed| timed.tick > 520));
    let fresh = toy;
    let game = kepler_replay::play(&kept, fresh(), fresh).unwrap();
    assert_eq!(game.world().hash().unwrap(), whole.hashes[600]);
}

#[test]
fn a_host_keeps_a_minute_unless_told_otherwise() {
    assert_eq!(Config::DEFAULT.keep, 3600);
    assert_eq!(Config::default(), Config::DEFAULT);
}
