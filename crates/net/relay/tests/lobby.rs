//! The lobby over connections in memory: codes, joins, ready, start, refusals and limits.

use kepler_relay::{
    BadCode, Channel, Code, Lobby, LobbyClient, LobbyEvent, LobbyLimits, LobbyRefusal, Member,
    Peer, Received, Relay, SendError, Start, Transport,
    lobby::{ALPHABET, CODE_LEN},
};
use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};
use std::rc::Rc;

type Queue = Rc<RefCell<VecDeque<Received>>>;

/// One end of a lossless connection in memory.
struct Memory {
    out: Queue,
    inbox: Queue,
}

impl Transport for Memory {
    fn max_datagram(&self) -> usize {
        1200
    }

    fn send(&mut self, channel: Channel, bytes: Vec<u8>) -> Result<(), SendError> {
        self.out.borrow_mut().push_back(Received { channel, bytes });
        Ok(())
    }

    fn receive(&mut self) -> Option<Received> {
        self.inbox.borrow_mut().pop_front()
    }
}

fn pair() -> (Memory, Memory) {
    let (a, b) = (Queue::default(), Queue::default());
    (
        Memory {
            out: a.clone(),
            inbox: b.clone(),
        },
        Memory { out: b, inbox: a },
    )
}

fn client(lobby: &mut Lobby<Memory>, now: u64) -> LobbyClient<Memory> {
    let (mine, theirs) = pair();
    lobby.add(theirs, now).unwrap();
    LobbyClient::new(mine)
}

fn events(client: &mut LobbyClient<Memory>) -> Vec<LobbyEvent> {
    std::iter::from_fn(|| client.receive()).collect()
}

fn member(id: u32, name: &str, ready: bool) -> Member {
    Member {
        id,
        name: name.into(),
        ready,
    }
}

/// A lobby that `ada` created and `bob` joined.
fn two(lobby: &mut Lobby<Memory>) -> (LobbyClient<Memory>, LobbyClient<Memory>, Code) {
    let mut ada = client(lobby, 0);
    let mut bob = client(lobby, 0);
    ada.create("ada", b"map=dunes").unwrap();
    lobby.pump(0);
    assert_eq!(events(&mut ada), [LobbyEvent::Changed]);
    let code = ada.view().unwrap().code;
    bob.join(
        Code::parse(&code.to_string().to_lowercase()).unwrap(),
        "bob",
    )
    .unwrap();
    lobby.pump(1);
    assert_eq!(events(&mut ada), [LobbyEvent::Changed]);
    assert_eq!(events(&mut bob), [LobbyEvent::Changed]);
    (ada, bob, code)
}

#[test]
fn two_players_join_by_code_and_start_with_the_same_seed_settings_and_peers() {
    let mut lobby = Lobby::new(LobbyLimits::DEFAULT);
    let (mut ada, mut bob, code) = two(&mut lobby);
    let seen = ada.view().unwrap().clone();
    assert_eq!(seen.code, code);
    assert_eq!((seen.you, seen.creator), (0, 0));
    assert_eq!(
        seen.members,
        [member(0, "ada", false), member(1, "bob", false)]
    );
    let theirs = bob.view().unwrap();
    assert_eq!((theirs.you, theirs.creator), (1, 0));
    assert_eq!(theirs.members, seen.members);

    bob.ready(true).unwrap();
    lobby.pump(2);
    assert_eq!(events(&mut ada), [LobbyEvent::Changed]);
    assert_eq!(events(&mut bob), [LobbyEvent::Changed]);
    let both = [member(0, "ada", false), member(1, "bob", true)];
    assert_eq!(ada.view().unwrap().members, both);
    assert_eq!(bob.view().unwrap().members, both);

    // Not everybody is ready, and only the creator starts.
    ada.start().unwrap();
    bob.start().unwrap();
    lobby.pump(3);
    assert_eq!(
        events(&mut ada),
        [LobbyEvent::Refused(LobbyRefusal::NotReady)]
    );
    assert_eq!(
        events(&mut bob),
        [LobbyEvent::Refused(LobbyRefusal::NotCreator)]
    );
    assert!(
        ada.view().is_some(),
        "a refused start leaves the lobby open"
    );

    ada.ready(true).unwrap();
    ada.start().unwrap();
    lobby.pump(4);
    let start = |client: &mut LobbyClient<Memory>| match events(client).pop() {
        Some(LobbyEvent::Started(start)) => start,
        other => panic!("no start: {other:?}"),
    };
    let (a, b) = (start(&mut ada), start(&mut bob));
    let peers = vec![(0, "ada".to_string()), (1, "bob".to_string())];
    assert_eq!((a.you, b.you), (0, 1));
    assert_eq!(a.settings, b"map=dunes");
    assert_eq!(a.peers, peers);
    assert_eq!(
        Start {
            you: 0,
            ..b.clone()
        },
        a
    );
    assert!(ada.view().is_none() && bob.view().is_none());
    assert_eq!(lobby.lobbies(), 0);

    // They meet in the relay's room as the ids the lobby gave them.
    let mut relay = Relay::new(Default::default());
    let mut join = |start: &Start| {
        let (mine, relays) = pair();
        relay.add(relays, 0).unwrap();
        Peer::join(mine, start.room, start.you, |_| 0).unwrap()
    };
    let (mut pa, mut pb) = (join(&a), join(&b));
    relay.pump(0);
    pa.send_to(b.you, Channel::Ordered, b"hi".to_vec()).unwrap();
    relay.pump(1);
    let got = pb.receive_from().unwrap();
    assert_eq!((got.0, got.1.bytes), (a.you, b"hi".to_vec()));
}

#[test]
fn a_started_lobby_gives_another_seed_and_room_than_the_next() {
    let mut lobby = Lobby::new(LobbyLimits::DEFAULT);
    let mut starts = vec![];
    for _ in 0..2 {
        let mut ada = client(&mut lobby, 0);
        ada.create("ada", &[]).unwrap();
        ada.ready(true).unwrap();
        ada.start().unwrap();
        lobby.pump(0);
        match events(&mut ada).pop() {
            Some(LobbyEvent::Started(start)) => starts.push(start),
            other => panic!("no start: {other:?}"),
        }
    }
    assert_ne!(starts[0].seed, starts[1].seed);
    assert_ne!(starts[0].room, starts[1].room);
    assert_eq!(starts[0].peers, [(0, "ada".to_string())]);
}

#[test]
fn a_wrong_code_says_so_and_the_player_may_try_again() {
    let mut lobby = Lobby::new(LobbyLimits::DEFAULT);
    let (_ada, _bob, code) = two(&mut lobby);
    let mut eve = client(&mut lobby, 0);
    let wrong = if code == Code::parse("22-222").unwrap() {
        "33-333"
    } else {
        "22-222"
    };
    eve.join(Code::parse(wrong).unwrap(), "eve").unwrap();
    lobby.pump(2);
    assert_eq!(
        events(&mut eve),
        [LobbyEvent::Refused(LobbyRefusal::WrongCode)]
    );
    eve.join(code, "eve").unwrap();
    lobby.pump(3);
    assert_eq!(events(&mut eve), [LobbyEvent::Changed]);
    assert_eq!(eve.view().unwrap().you, 2);
}

#[test]
fn a_code_expires_and_says_so() {
    let limits = LobbyLimits {
        code_for: 100,
        join_within: 1_000,
        ..LobbyLimits::DEFAULT
    };
    let mut lobby = Lobby::new(limits);
    let (mut ada, mut bob, code) = two(&mut lobby);
    lobby.pump(99);
    assert_eq!(lobby.lobbies(), 1);
    lobby.pump(100);
    assert_eq!(lobby.lobbies(), 0);
    assert_eq!(
        events(&mut ada),
        [LobbyEvent::Refused(LobbyRefusal::Expired)]
    );
    assert_eq!(
        events(&mut bob),
        [LobbyEvent::Refused(LobbyRefusal::Expired)]
    );
    assert!(ada.view().is_none());

    let mut eve = client(&mut lobby, 100);
    eve.join(code, "eve").unwrap();
    lobby.pump(150);
    assert_eq!(
        events(&mut eve),
        [LobbyEvent::Refused(LobbyRefusal::Expired)]
    );

    // Much later the lobby forgets it, and the code is merely wrong.
    eve.join(code, "eve").unwrap();
    lobby.pump(250);
    assert_eq!(
        events(&mut eve),
        [LobbyEvent::Refused(LobbyRefusal::WrongCode)]
    );
}

#[test]
fn the_code_of_a_started_match_expires() {
    let mut lobby = Lobby::new(LobbyLimits::DEFAULT);
    let mut ada = client(&mut lobby, 0);
    ada.create("ada", &[]).unwrap();
    lobby.pump(0);
    events(&mut ada);
    let code = ada.view().unwrap().code;
    ada.ready(true).unwrap();
    ada.start().unwrap();
    lobby.pump(1);
    let mut bob = client(&mut lobby, 1);
    bob.join(code, "bob").unwrap();
    lobby.pump(2);
    assert_eq!(
        events(&mut bob),
        [LobbyEvent::Refused(LobbyRefusal::Expired)]
    );
}

#[test]
fn the_lobby_closes_when_its_creator_leaves_and_not_when_another_does() {
    let mut lobby = Lobby::new(LobbyLimits::DEFAULT);
    let (mut ada, mut bob, _) = two(&mut lobby);
    let mut cy = client(&mut lobby, 0);
    cy.join(ada.view().unwrap().code, "cy").unwrap();
    lobby.pump(2);
    events(&mut ada);
    events(&mut bob);
    events(&mut cy);
    // The connections are numbered in the order they came: ada 0, bob 1, cy 2.
    lobby.remove(kepler_relay::Link(1), 3).unwrap();
    assert_eq!(events(&mut ada), [LobbyEvent::Changed]);
    let names: Vec<_> = ada.view().unwrap().members.iter().map(|m| m.id).collect();
    assert_eq!(names, [0, 2]);
    assert_eq!(events(&mut cy), [LobbyEvent::Changed]);
    lobby.retain(
        |transport| !Rc::ptr_eq(&transport.out, &ada.get_ref().inbox),
        4,
    );
    assert_eq!(
        events(&mut cy),
        [LobbyEvent::Refused(LobbyRefusal::Expired)]
    );
    assert_eq!((lobby.lobbies(), lobby.connections()), (0, 1));
}

#[test]
fn limits_refuse_a_full_lobby_a_full_server_and_long_names_or_settings() {
    let limits = LobbyLimits {
        lobbies: 1,
        members: 2,
        name: 4,
        settings: 9,
        ..LobbyLimits::DEFAULT
    };
    let mut lobby = Lobby::new(limits);
    let (_ada, _bob, code) = two(&mut lobby);
    let mut cy = client(&mut lobby, 0);
    cy.join(code, "cy").unwrap();
    cy.create("cy", &[]).unwrap();
    cy.create("cyrus", &[]).unwrap();
    cy.create("cy", b"0123456789").unwrap();
    lobby.pump(1);
    assert_eq!(
        events(&mut cy),
        [
            LobbyEvent::Refused(LobbyRefusal::LobbyFull),
            LobbyEvent::Refused(LobbyRefusal::Full),
            LobbyEvent::Refused(LobbyRefusal::TooLong),
            LobbyEvent::Refused(LobbyRefusal::TooLong),
        ]
    );
    assert!(cy.view().is_none());

    let mut none = Lobby::new(LobbyLimits {
        members: 0,
        ..limits
    });
    let mut dan = client(&mut none, 0);
    dan.create("dan", &[]).unwrap();
    none.pump(0);
    assert_eq!(events(&mut dan), [LobbyEvent::Refused(LobbyRefusal::Full)]);
}

#[test]
fn messages_that_dont_fit_where_the_player_stands_are_refused() {
    let mut lobby = Lobby::new(LobbyLimits::DEFAULT);
    let (mut ada, _bob, code) = two(&mut lobby);
    let (mut raw, theirs) = pair();
    lobby.add(theirs, 0).unwrap();
    let sends: [(Channel, &[u8]); 7] = [
        (Channel::Ordered, b"Y\x01"),         // ready, in no lobby
        (Channel::Ordered, b"G"),             // start, in no lobby
        (Channel::Ordered, b""),              // nothing
        (Channel::Message, b"C\x02cy"),       // not on the ordered channel
        (Channel::Ordered, b"C\x09cy"),       // a name cut short
        (Channel::Ordered, b"C\x02\xff\xfe"), // a name that isn't UTF-8
        (Channel::Ordered, b"J00000\x02cy"),  // a code that no lobby gives
    ];
    for (channel, bytes) in sends {
        raw.send(channel, bytes.to_vec()).unwrap();
    }
    lobby.pump(1);
    let mut client = LobbyClient::new(raw);
    let mut expected = vec![LobbyEvent::Refused(LobbyRefusal::Wrong); 6];
    expected.push(LobbyEvent::Refused(LobbyRefusal::WrongCode));
    assert_eq!(events(&mut client), expected);

    // In a lobby: a second create or join, and a ready or start with extra bytes.
    let mut raw = client.into_inner();
    raw.send(
        Channel::Ordered,
        [
            b"J".as_slice(),
            &code.to_string().replace('-', "").into_bytes(),
            b"\x02cy",
        ]
        .concat(),
    )
    .unwrap();
    lobby.pump(2);
    let mut client = LobbyClient::new(raw);
    assert_eq!(events(&mut client), [LobbyEvent::Changed]);
    let mut raw = client.into_inner();
    for bytes in [
        &b"C\x02cy"[..],
        b"J22222\x02cy",
        b"Y\x02",
        b"Y\x01\x00",
        b"Gx",
    ] {
        raw.send(Channel::Ordered, bytes.to_vec()).unwrap();
    }
    lobby.pump(3);
    let mut client = LobbyClient::new(raw);
    assert_eq!(
        events(&mut client),
        vec![LobbyEvent::Refused(LobbyRefusal::Wrong); 5]
    );
    events(&mut ada);
}

#[test]
fn a_client_drops_what_a_lobby_never_sends() {
    let (mut lobby_end, mine) = pair();
    let mut client = LobbyClient::new(mine);
    for bytes in [&b"X"[..], b"", b"R\x00", b"R\x09", b"M00", b"G\x01"] {
        lobby_end.send(Channel::Ordered, bytes.to_vec()).unwrap();
    }
    assert_eq!(client.receive(), None);
}

#[test]
fn connections_in_no_lobby_are_let_go_and_limited() {
    let limits = LobbyLimits {
        pending: 2,
        join_within: 10,
        ..LobbyLimits::DEFAULT
    };
    let mut lobby = Lobby::new(limits);
    let mut ada = client(&mut lobby, 0);
    let _bob = client(&mut lobby, 0);
    assert!(lobby.add(pair().0, 0).is_none());
    assert_eq!(lobby.pending(), 2);
    ada.create("ada", &[]).unwrap();
    lobby.pump(5);
    assert_eq!(lobby.pending(), 1);
    lobby.pump(11);
    // Bob sat in no lobby for too long; ada is in one.
    assert_eq!((lobby.connections(), lobby.pending()), (1, 0));
    assert!(lobby.remove(kepler_relay::Link(1), 12).is_none());
}

#[test]
fn codes_are_short_unambiguous_and_read_as_typed() {
    for bad in b"0O1I" {
        assert!(!ALPHABET.contains(bad));
    }
    assert_eq!(ALPHABET.iter().collect::<BTreeSet<_>>().len(), 32);
    let code = Code::parse("k7-pq2").unwrap();
    assert_eq!(code.to_string(), "K7-PQ2");
    assert_eq!(Code::parse(" K7 PQ2 "), Ok(code));
    assert_eq!(Code::parse("K7PQ"), Err(BadCode::Length));
    assert_eq!(Code::parse("K7-PQ22X"), Err(BadCode::Length));
    assert_eq!(Code::parse("K7-PQ0"), Err(BadCode::Sign('0')));
    assert_eq!(Code::parse("K7-PQO"), Err(BadCode::Sign('O')));
    assert_eq!(Code::parse("K7-PQé"), Err(BadCode::Sign('é')));
    assert!(BadCode::Sign('1').to_string().contains("no 0, O, 1 or I"));
    assert!(BadCode::Length.to_string().contains("K7-PQ2"));

    // The lobby's codes are of the alphabet, and differ.
    let mut lobby = Lobby::new(LobbyLimits::DEFAULT);
    let mut seen = BTreeSet::new();
    for _ in 0..50 {
        let mut ada = client(&mut lobby, 0);
        ada.create("ada", &[]).unwrap();
        lobby.pump(0);
        events(&mut ada);
        let text = ada.view().unwrap().code.to_string();
        assert_eq!(text.len(), CODE_LEN + 1);
        assert_eq!(Code::parse(&text).unwrap().to_string(), text);
        seen.insert(text);
    }
    assert_eq!(seen.len(), 50);
}

/// Starts a match of one player, `ada`, and gives its code and start.
fn solo(lobby: &mut Lobby<Memory>, now: u64) -> (LobbyClient<Memory>, Code, Start) {
    let mut ada = client(lobby, now);
    ada.create("ada", &[]).unwrap();
    lobby.pump(now);
    events(&mut ada);
    let code = ada.view().unwrap().code;
    ada.ready(true).unwrap();
    ada.start().unwrap();
    lobby.pump(now);
    match events(&mut ada).pop() {
        Some(LobbyEvent::Started(start)) => (ada, code, start),
        other => panic!("no start: {other:?}"),
    }
}

#[test]
fn codes_seeds_and_rooms_are_each_a_draw_of_the_source() {
    // A seed and a room that a player sees tell nothing of the next code: no state of the lobby
    // links one draw to the next.
    let draws = [0, 0xAAAA_AAAA_AAAA_AAAA, 0x5555_5555_5555_5555, 31, 7, 9];
    let mut next = draws.into_iter();
    let mut lobby = Lobby::with_random(LobbyLimits::DEFAULT, move || next.next().unwrap());
    let (_ada, code, start) = solo(&mut lobby, 0);
    assert_eq!(code, Code::parse("22-222").unwrap());
    assert_eq!((start.seed, start.room), (draws[1], draws[2]));
    let (_bob, code, start) = solo(&mut lobby, 1);
    assert_eq!(code, Code::parse("Z2-222").unwrap());
    assert_eq!((start.seed, start.room), (7, 9));
}

#[test]
fn the_os_gives_each_lobby_its_own_draws() {
    let (_, _, a) = solo(&mut Lobby::new(LobbyLimits::DEFAULT), 0);
    let (_, _, b) = solo(&mut Lobby::new(LobbyLimits::DEFAULT), 0);
    assert_ne!((a.seed, a.room), (b.seed, b.room));
}

#[test]
fn started_matches_keep_few_expired_codes() {
    // Four expired codes for each lobby: a player who starts match after match can't fill the
    // memory with them.
    let limits = LobbyLimits {
        lobbies: 1,
        ..LobbyLimits::DEFAULT
    };
    let mut lobby = Lobby::new(limits);
    let codes: Vec<Code> = (0..6).map(|now| solo(&mut lobby, now).1).collect();
    let mut eve = client(&mut lobby, 6);
    for (code, why) in [
        (codes[0], LobbyRefusal::WrongCode),
        (codes[1], LobbyRefusal::WrongCode),
        (codes[2], LobbyRefusal::Expired),
        (codes[5], LobbyRefusal::Expired),
    ] {
        eve.join(code, "eve").unwrap();
        lobby.pump(6);
        assert_eq!(events(&mut eve), [LobbyEvent::Refused(why)], "{code}");
    }
}

/// With room for one connection in no lobby, the lobby of `ada` and `bob` ends at the time `end`
/// gives, with the last event that each then gets: ada goes back to no lobby, bob may only read
/// how the lobby ended.
fn ends_with_one_pending(
    end: impl FnOnce(&mut Lobby<Memory>, &mut LobbyClient<Memory>, &mut LobbyClient<Memory>) -> u64,
    last: fn(&LobbyEvent) -> bool,
) {
    let limits = LobbyLimits {
        pending: 1,
        join_within: 100,
        code_for: 50,
        ..LobbyLimits::DEFAULT
    };
    let mut lobby = Lobby::new(limits);
    let mut ada = client(&mut lobby, 0);
    ada.create("ada", &[]).unwrap();
    lobby.pump(0);
    events(&mut ada);
    let mut bob = client(&mut lobby, 0);
    bob.join(ada.view().unwrap().code, "bob").unwrap();
    lobby.pump(0);
    assert_eq!(lobby.pending(), 0);
    let now = end(&mut lobby, &mut ada, &mut bob);
    assert_eq!((lobby.pending(), lobby.connections()), (1, 2));
    assert!(lobby.add(pair().0, now).is_none());
    for client in [&mut ada, &mut bob] {
        let got = events(client).pop().unwrap();
        assert!(last(&got), "{got:?}");
    }

    // Bob is refused whatever it asks, and let go after `join_within`. Ada may create again.
    bob.create("bob", &[]).unwrap();
    ada.create("ada", &[]).unwrap();
    lobby.pump(now);
    assert_eq!(events(&mut bob), [LobbyEvent::Refused(LobbyRefusal::Full)]);
    assert_eq!(events(&mut ada), [LobbyEvent::Changed]);
    lobby.pump(now + 100);
    assert_eq!(lobby.connections(), 2);
    lobby.pump(now + 101);
    assert_eq!(lobby.connections(), 1);
}

#[test]
fn a_started_lobby_gives_back_no_more_pending_connections_than_the_limit() {
    ends_with_one_pending(
        |lobby, ada, bob| {
            ada.ready(true).unwrap();
            bob.ready(true).unwrap();
            lobby.pump(1);
            ada.start().unwrap();
            lobby.pump(1);
            1
        },
        |event| matches!(event, LobbyEvent::Started(_)),
    );
}

#[test]
fn an_expired_lobby_gives_back_no_more_pending_connections_than_the_limit() {
    ends_with_one_pending(
        |lobby, _, _| {
            lobby.pump(50);
            50
        },
        |event| *event == LobbyEvent::Refused(LobbyRefusal::Expired),
    );
}

#[test]
fn repeated_starts_keep_few_connections_that_leave() {
    // With room for one connection in no lobby, ada starts match after match, each with a fresh
    // guest, within one `join_within`. The guests that leave are bounded too: the oldest go.
    let limits = LobbyLimits {
        pending: 1,
        members: 2,
        ..LobbyLimits::DEFAULT
    };
    let mut lobby = Lobby::new(limits);
    let mut ada = client(&mut lobby, 0);
    let mut guests = vec![];
    for now in 0..10 {
        ada.create("ada", &[]).unwrap();
        lobby.pump(now);
        events(&mut ada);
        let mut guest = client(&mut lobby, now);
        guest.join(ada.view().unwrap().code, "guest").unwrap();
        lobby.pump(now);
        guest.ready(true).unwrap();
        ada.ready(true).unwrap();
        lobby.pump(now);
        ada.start().unwrap();
        lobby.pump(now);
        assert!(matches!(
            events(&mut ada).pop(),
            Some(LobbyEvent::Started(_))
        ));
        // The newest guest may still read how its lobby ended.
        assert!(matches!(
            events(&mut guest).pop(),
            Some(LobbyEvent::Started(_))
        ));
        guests.push(guest);
        assert!(
            lobby.connections() <= 1 + 2,
            "{now}: {}",
            lobby.connections()
        );
    }
    assert_eq!(lobby.pending(), 1);
}

#[test]
fn each_refusal_says_why() {
    let all = [
        LobbyRefusal::WrongCode,
        LobbyRefusal::Expired,
        LobbyRefusal::LobbyFull,
        LobbyRefusal::Full,
        LobbyRefusal::NotCreator,
        LobbyRefusal::NotReady,
        LobbyRefusal::TooLong,
        LobbyRefusal::Wrong,
    ];
    let texts: BTreeSet<String> = all.iter().map(|r| r.to_string()).collect();
    assert_eq!(texts.len(), all.len());
    assert!(LobbyRefusal::WrongCode.to_string().contains("code"));
    assert!(LobbyRefusal::Expired.to_string().contains("expired"));
}

#[test]
fn lobbies_that_end_in_one_pump_each_keep_every_member_that_leaves() {
    // Two lobbies of two expire in the same pump, with room for one connection in no lobby.
    // The creators came first, so the lobby that ends second holds an older connection than the
    // guest of the first. The guest of the first goes, not a member of the lobby ending now.
    let limits = LobbyLimits {
        pending: 1,
        members: 2,
        code_for: 50,
        ..LobbyLimits::DEFAULT
    };
    let mut lobby = Lobby::new(limits);
    let add = |lobby: &mut Lobby<Memory>| {
        let (mine, theirs) = pair();
        let link = lobby.add(theirs, 0).unwrap();
        (LobbyClient::new(mine), link)
    };
    let (mut ada, ada_link) = add(&mut lobby);
    ada.create("ada", &[]).unwrap();
    lobby.pump(0);
    let (mut bob, bob_link) = add(&mut lobby);
    bob.create("bob", &[]).unwrap();
    lobby.pump(0);
    events(&mut ada);
    events(&mut bob);
    let (mut cy, _) = add(&mut lobby);
    cy.join(ada.view().unwrap().code, "cy").unwrap();
    lobby.pump(0);
    let (mut di, _) = add(&mut lobby);
    di.join(bob.view().unwrap().code, "di").unwrap();
    lobby.pump(0);
    assert_eq!(lobby.lobbies(), 2);
    lobby.pump(50);
    assert_eq!(lobby.lobbies(), 0);
    assert_eq!(lobby.connections(), 3);
    assert!(lobby.remove(ada_link, 50).is_some(), "ada was let go");
    assert!(lobby.remove(bob_link, 50).is_some(), "bob was let go");
}
