//! Each impairment alone, all of them together, and the same seed giving the same run.

use kepler_netsim::{
    Chance, Channel, Impairments, Network, SendError, Side, Stats, Time, Transport,
};

/// What B saw: when, on which channel, and the number that A wrote into the bytes.
type Trace = Vec<(Time, Channel, u32)>;

/// A sends `count` packets on `channel`, one per unit of time, each holding its number in `size`
/// bytes. B reads at every unit until nothing is on its way.
fn run(
    seed: u64,
    impairments: Impairments,
    channel: Channel,
    count: u32,
    size: usize,
) -> (Trace, Stats) {
    let mut network = Network::symmetric(seed, impairments);
    let mut trace = vec![];
    let mut sent = 0;
    while sent < count || network.in_flight(Side::B) > 0 {
        if sent < count {
            let mut bytes = vec![0; size.max(4)];
            bytes[..4].copy_from_slice(&sent.to_le_bytes());
            network.endpoint(Side::A).send(channel, bytes).unwrap();
            sent += 1;
        }
        let now = network.now();
        let mut b = network.endpoint(Side::B);
        while let Some(received) = b.receive() {
            let number = u32::from_le_bytes(received.bytes[..4].try_into().unwrap());
            trace.push((now, received.channel, number));
        }
        network.advance(1);
    }
    (trace, network.stats(Side::A))
}

fn datagrams(seed: u64, impairments: Impairments) -> (Trace, Stats) {
    run(seed, impairments, Channel::Datagram, 400, 4)
}

fn numbers(trace: &Trace) -> Vec<u32> {
    trace.iter().map(|&(_, _, n)| n).collect()
}

/// How long each packet took, by its number. A packet sent at `n` is number `n`.
fn delays(trace: &Trace) -> Vec<Time> {
    trace.iter().map(|&(at, _, n)| at - Time::from(n)).collect()
}

fn in_order(trace: &Trace) -> bool {
    numbers(trace).is_sorted()
}

const ALL: Impairments = Impairments {
    delay: 9,
    jitter: 4,
    loss: Chance::percent(5),
    duplicate: Chance::percent(5),
    reorder: Chance::percent(5),
    reorder_hold: 6,
    retransmit: 0,
    mtu: 1200,
};

#[test]
fn the_same_seed_gives_the_same_run() {
    // Messages of 3000 bytes take three packets each.
    for (channel, size) in [
        (Channel::Datagram, 4),
        (Channel::Message, 3000),
        (Channel::Ordered, 3000),
    ] {
        let first = run(42, ALL, channel, 400, size);
        let again = run(42, ALL, channel, 400, size);
        assert_eq!(first, again, "{channel:?}");
        let other = run(43, ALL, channel, 400, size);
        assert_ne!(
            first.0, other.0,
            "{channel:?}: another seed gives another run"
        );
    }
}

#[test]
fn a_perfect_link_delivers_everything_at_once_in_order() {
    let (trace, stats) = datagrams(1, Impairments::NONE);
    assert_eq!(numbers(&trace), (0..400).collect::<Vec<_>>());
    assert!(delays(&trace).iter().all(|&d| d == 0));
    assert_eq!(
        stats,
        Stats {
            sent: 400,
            delivered: 400,
            ..Stats::default()
        }
    );
}

#[test]
fn delay_alone_delays_every_packet_the_same() {
    let (trace, stats) = datagrams(
        1,
        Impairments {
            delay: 9,
            ..Impairments::NONE
        },
    );
    assert_eq!(numbers(&trace), (0..400).collect::<Vec<_>>());
    assert!(delays(&trace).iter().all(|&d| d == 9));
    assert_eq!(
        stats,
        Stats {
            sent: 400,
            delivered: 400,
            ..Stats::default()
        }
    );
}

#[test]
fn jitter_alone_varies_the_delay_and_so_the_order() {
    let (trace, stats) = datagrams(
        1,
        Impairments {
            jitter: 4,
            ..Impairments::NONE
        },
    );
    let delays = delays(&trace);
    assert_eq!(trace.len(), 400);
    for d in 0..=4 {
        assert!(delays.contains(&d), "a delay of {d} happens");
    }
    assert!(delays.iter().all(|&d| d <= 4));
    assert!(!in_order(&trace));
    assert_eq!(
        stats,
        Stats {
            sent: 400,
            delivered: 400,
            ..Stats::default()
        }
    );
}

#[test]
fn loss_alone_drops_some_packets_and_keeps_the_rest_on_time() {
    let (trace, stats) = datagrams(
        1,
        Impairments {
            loss: Chance::percent(10),
            ..Impairments::NONE
        },
    );
    assert!(in_order(&trace));
    assert!(delays(&trace).iter().all(|&d| d == 0));
    assert!(
        (20..60).contains(&stats.lost),
        "about 40 of 400: {}",
        stats.lost
    );
    assert_eq!(trace.len() as u64, 400 - stats.lost);
    assert_eq!(
        stats,
        Stats {
            sent: 400,
            lost: stats.lost,
            delivered: 400 - stats.lost,
            ..Stats::default()
        }
    );
}

#[test]
fn duplicates_alone_deliver_some_packets_twice() {
    let (trace, stats) = datagrams(
        1,
        Impairments {
            duplicate: Chance::percent(10),
            ..Impairments::NONE
        },
    );
    assert!(in_order(&trace));
    assert!(
        (20..60).contains(&stats.duplicated),
        "about 40 of 400: {}",
        stats.duplicated
    );
    assert_eq!(trace.len() as u64, 400 + stats.duplicated);
    let mut unique = numbers(&trace);
    unique.dedup();
    assert_eq!(unique, (0..400).collect::<Vec<_>>());
    assert_eq!(stats.lost + stats.reordered + stats.retransmitted, 0);
}

#[test]
fn reordering_alone_holds_some_packets_back() {
    let reorder = Impairments {
        reorder: Chance::percent(10),
        reorder_hold: 3,
        ..Impairments::NONE
    };
    let (trace, stats) = datagrams(1, reorder);
    assert_eq!(trace.len(), 400);
    let held = delays(&trace).iter().filter(|&&d| d == 3).count() as u64;
    assert!(delays(&trace).iter().all(|&d| d == 0 || d == 3));
    assert_eq!(held, stats.reordered);
    assert!((20..60).contains(&held), "about 40 of 400: {held}");
    assert!(!in_order(&trace));
    assert_eq!(stats.lost + stats.duplicated, 0);
}

#[test]
fn turning_one_impairment_on_leaves_the_others_as_they_were() {
    // A run that failed keeps failing the same way when someone adds jitter to look closer.
    let loss = Impairments {
        loss: Chance::percent(10),
        ..Impairments::NONE
    };
    let (alone, _) = datagrams(5, loss);
    let (with_jitter, _) = datagrams(5, Impairments { jitter: 4, ..loss });
    let mut lost_alone = numbers(&alone);
    let mut lost_with_jitter = numbers(&with_jitter);
    lost_alone.sort_unstable();
    lost_with_jitter.sort_unstable();
    assert_eq!(lost_alone, lost_with_jitter);
}

/// Each arrival as its number and how long it took, sorted, so that two runs compare as sets.
fn arrivals(trace: &Trace) -> Vec<(u32, Time)> {
    let mut arrivals: Vec<_> = numbers(trace).into_iter().zip(delays(trace)).collect();
    arrivals.sort_unstable();
    arrivals
}

/// Whether every arrival of `part` is also in `whole`, as many times. Both are sorted.
fn contains_all(whole: &[(u32, Time)], part: &[(u32, Time)]) -> bool {
    let mut rest = whole.iter();
    part.iter().all(|p| rest.any(|w| w == p))
}

/// Jitter and reordering, which a draw too many or too few would shift.
const TIMING: Impairments = Impairments {
    delay: 9,
    jitter: 4,
    reorder: Chance::percent(10),
    reorder_hold: 6,
    ..Impairments::NONE
};

#[test]
fn duplicates_leave_the_originals_on_time() {
    let (plain, _) = datagrams(5, TIMING);
    let doubled = Impairments {
        duplicate: Chance::percent(20),
        ..TIMING
    };
    let (with_copies, stats) = datagrams(5, doubled);
    assert!(stats.duplicated > 40, "{}", stats.duplicated);
    assert_eq!(with_copies.len() as u64, 400 + stats.duplicated);
    assert!(contains_all(&arrivals(&with_copies), &arrivals(&plain)));
}

#[test]
fn loss_leaves_the_survivors_on_time() {
    // Also with copies, whose own draws must not shift when the packet before them is lost.
    for duplicate in [Chance::NEVER, Chance::percent(20)] {
        let lossless = Impairments {
            duplicate,
            ..TIMING
        };
        let lossy = Impairments {
            loss: Chance::percent(20),
            ..lossless
        };
        let (all, _) = datagrams(5, lossless);
        let (survivors, stats) = datagrams(5, lossy);
        assert!(stats.lost > 40, "{}", stats.lost);
        assert!(
            contains_all(&arrivals(&all), &arrivals(&survivors)),
            "{duplicate:?}"
        );
    }
}

#[test]
fn loss_leaves_the_timing_of_message_packets_as_it_was() {
    // A message that is lost only waits for the retransmits: its own trip is drawn as before.
    let lossy = Impairments {
        loss: Chance::percent(20),
        retransmit: 1000,
        ..TIMING
    };
    let (all, _) = run(5, TIMING, Channel::Message, 400, 4);
    let (some_late, stats) = run(5, lossy, Channel::Message, 400, 4);
    assert!(stats.retransmitted > 40);
    let on_time: Vec<_> = arrivals(&some_late)
        .into_iter()
        .filter(|&(_, d)| d < 1000)
        .collect();
    assert!(on_time.len() > 200);
    assert!(contains_all(&arrivals(&all), &on_time));
}

#[test]
fn messages_arrive_once_whatever_the_loss() {
    let lossy = Impairments {
        delay: 5,
        loss: Chance::percent(30),
        ..ALL
    };
    let (trace, stats) = run(1, lossy, Channel::Message, 300, 4);
    let mut got = numbers(&trace);
    got.sort_unstable();
    assert_eq!(got, (0..300).collect::<Vec<_>>());
    assert_eq!(stats.lost + stats.duplicated, 0);
    assert!(stats.retransmitted > 50);
    // A lost packet waits a round trip, twice the delay, before it goes again.
    assert!(delays(&trace).iter().any(|&d| d >= 15));
    assert!(
        !in_order(&trace),
        "a message on its own stream may overtake another"
    );
}

#[test]
fn ordered_messages_keep_their_order_and_wait_for_each_other() {
    let lossy = Impairments {
        delay: 5,
        loss: Chance::percent(30),
        ..ALL
    };
    let (trace, stats) = run(1, lossy, Channel::Ordered, 300, 4);
    assert_eq!(numbers(&trace), (0..300).collect::<Vec<_>>());
    assert!(stats.retransmitted > 50);
    let (unordered, _) = run(1, lossy, Channel::Message, 300, 4);
    let total = |t: &Trace| delays(t).iter().sum::<Time>();
    assert!(
        total(&trace) > total(&unordered),
        "one ordered stream holds back what follows a loss"
    );
}

#[test]
fn a_large_message_is_split_and_waits_for_every_packet() {
    let lossy = Impairments {
        loss: Chance::percent(20),
        retransmit: 10,
        ..Impairments::NONE
    };
    let (small, _) = run(3, lossy, Channel::Message, 200, 1000);
    let (large, stats) = run(3, lossy, Channel::Message, 200, 6000);
    assert_eq!(large.len(), 200);
    let late = |t: &Trace| delays(t).iter().filter(|&&d| d > 0).count();
    // One packet is lost 20% of the time, one of five far more often.
    assert!(
        late(&large) > 2 * late(&small),
        "{} against {}",
        late(&large),
        late(&small)
    );
    assert!(stats.retransmitted > 100);
}

#[test]
fn a_datagram_larger_than_a_packet_is_refused() {
    let mut network = Network::symmetric(
        1,
        Impairments {
            mtu: 100,
            ..Impairments::NONE
        },
    );
    let mut a = network.endpoint(Side::A);
    assert_eq!(a.max_datagram(), 100);
    assert_eq!(a.send(Channel::Datagram, vec![0; 100]), Ok(()));
    let refused = a.send(Channel::Datagram, vec![0; 101]);
    assert_eq!(refused, Err(SendError::TooLarge { len: 101, max: 100 }));
    assert!(refused.unwrap_err().to_string().contains("101 bytes"));
    assert_eq!(a.send(Channel::Message, vec![0; 101]), Ok(()));
    assert_eq!(network.stats(Side::A).sent, 2);
}

#[test]
fn a_link_that_loses_everything_delivers_nothing() {
    let dead = Impairments {
        loss: Chance::ALWAYS,
        ..Impairments::NONE
    };
    let mut network = Network::symmetric(1, dead);
    let mut a = network.endpoint(Side::A);
    for channel in [
        Channel::Datagram,
        Channel::Message,
        Channel::Ordered,
        Channel::Ordered,
    ] {
        a.send(channel, vec![1]).unwrap();
    }
    assert_eq!(network.in_flight(Side::B), 0);
    assert_eq!(network.next_arrival(Side::B), None);
    assert_eq!(network.stats(Side::A).lost, 4);
}

#[test]
fn the_two_directions_are_separate() {
    let slow = Impairments {
        delay: 10,
        ..Impairments::NONE
    };
    let mut network = Network::new(1, Impairments::NONE, slow);
    network
        .endpoint(Side::A)
        .send(Channel::Datagram, b"up".to_vec())
        .unwrap();
    network
        .endpoint(Side::B)
        .send(Channel::Datagram, b"down".to_vec())
        .unwrap();
    assert_eq!(network.next_arrival(Side::B), Some(0));
    assert_eq!(network.next_arrival(Side::A), Some(10));
    assert_eq!(network.endpoint(Side::A).receive(), None);
    let up = network.endpoint(Side::B).receive().unwrap();
    assert_eq!((up.channel, up.bytes), (Channel::Datagram, b"up".to_vec()));
    network.advance_to(10);
    assert_eq!(network.endpoint(Side::A).receive().unwrap().bytes, b"down");
    assert_eq!(network.stats(Side::A).delivered, 1);
    assert_eq!(network.stats(Side::B).delivered, 1);
}

#[test]
#[should_panic(expected = "time goes back from 5 to 4")]
fn time_never_goes_back() {
    let mut network = Network::symmetric(1, Impairments::default());
    network.advance_to(5);
    network.advance_to(4);
}

#[test]
fn chances_stay_between_never_and_always() {
    assert_eq!(Chance::percent(2).get(), 20_000);
    assert_eq!(Chance::percent(150), Chance::ALWAYS);
    assert_eq!(Chance::per_million(2_000_000), Chance::ALWAYS);
    assert_eq!(Chance::default(), Chance::NEVER);
}

/// A transport that keeps no slot of its own sends each latest message as a message, so the
/// simulator delivers every one.
#[test]
fn latest_messages_go_as_messages_by_default() {
    let mut network = Network::symmetric(1, Impairments::NONE);
    for n in 0..3u8 {
        network
            .endpoint(Side::A)
            .send_latest(vec![n; 2000])
            .unwrap();
    }
    let mut b = network.endpoint(Side::B);
    let got: Vec<(Channel, u8)> =
        std::iter::from_fn(|| b.receive().map(|r| (r.channel, r.bytes[0]))).collect();
    assert_eq!(
        got,
        [
            (Channel::Message, 0),
            (Channel::Message, 1),
            (Channel::Message, 2)
        ]
    );
}
