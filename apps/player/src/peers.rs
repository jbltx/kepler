//! A run that several players share, peer to peer, with no server of the game: each runs the whole
//! project with the inputs of all, guesses those that haven't come, and runs again when a guess was
//! wrong (`kepler-rollback`). They meet in a room of a relay (`kepler-relay`), which forwards what
//! they send and reads none of it.
//!
//! Before the first tick, each peer says what it plays, see [`Hello`], and refuses one that plays
//! something else. The players are numbered by their ids in the room, from 0, and [`seats`] gives
//! them their roles, the same on each peer.
//!
//! What others send isn't trusted: it can end the run or make it wait, and nothing more.
//!
//! [`Shared::new`] takes a connection to a relay, a room and a number, wherever they come from. The
//! command line names them for now. Joining by code comes with #902: a started lobby gives the room
//! and the ids, and a page connects with the browser's transport, which [`Closes`] covers.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::{
    Result,
    join::Closes,
    project::{Played, ProjectShow},
    show::Show,
};
use kepler_project::Project;
use kepler_relay::{ALL, Channel, Peer, PeerId, Received, Room, SendError, Status, Transport};
use kepler_replay::{Game, Header};
use kepler_rollback::{Config, Session};
use kepler_runtime::{Actions, Input, MAX_PLAYERS, Pad, Seat, Seats, Taker};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A run that this player shares with others. Each frame, the player takes what came, runs the
/// ticks that are due and sends its inputs.
pub trait Peers<G: Game> {
    /// The game at the newest tick, guesses included.
    fn game(&self) -> &G;

    /// The person's number and role. `None` if no role takes them, so that they watch.
    fn seat(&self) -> Option<(u32, String)>;

    /// What the person holds from now on.
    fn input(&mut self, inputs: Vec<G::Input>);

    /// Takes what the others sent.
    fn receive(&mut self);

    /// How fast time goes here: a bit slower than 1 while this player runs ahead of the others.
    fn pace(&self) -> f32;

    /// Runs the newest ticks again if a guess was wrong, up to the same tick. Whether it did.
    ///
    /// # Errors
    /// If the game can't go on.
    fn correct(&mut self) -> Result<bool>;

    /// Runs the next tick, or waits for the inputs of others. Whether it ran.
    ///
    /// # Errors
    /// If the game can't go on.
    fn advance(&mut self) -> Result<bool>;

    /// Sends the others the inputs that they lack.
    fn send(&mut self);

    /// Whom or what the run waits for, such as `player 1`, once a person would notice.
    fn waits_for(&self) -> Option<String>;

    /// Why the run can't go on, once it can't.
    fn over(&self) -> Option<String>;

    /// The state hash after each tick whose inputs all came in this frame, in order.
    fn news(&self) -> &[u64];

    /// The run so far, without guesses.
    fn confirmed(&self) -> Confirmed<'_, G::Input>;
}

/// The ticks of a shared run whose inputs all came, for a replay.
pub struct Confirmed<'a, I> {
    /// By the tick that applies them: the seats, and what each player holds from then on.
    pub inputs: &'a BTreeMap<u64, Vec<I>>,
    pub ticks: u64,
    /// The state hash after them.
    pub hash: u64,
}

/// The roles of `players` players, by their numbers: each takes the first role that has a seat and
/// takes people, as if they had joined a server in that order. All peers give out the same.
fn seats(project: &Project, players: u32) -> Seats {
    let mut seats = Seats::new(project);
    for _ in 0..players {
        seats.join(Taker::Person);
    }
    seats
}

/// Of what peers say to each other. Another number means another way to say it.
const PROTOCOL: u32 = 1;

/// What each peer says first, as JSON on the ordered channel. Peers run together only if all of it
/// is the same: then the same inputs give the same states.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    protocol: u32,
    /// The project's name, for what the person reads.
    project: String,
    header: Header,
    players: u32,
    /// The state hash before the first tick, with the seats given.
    start: u64,
}

/// The most bytes of a [`Hello`]. Anything larger isn't one.
const MOST_HELLO: usize = 4096;
/// The most messages that one frame takes, so that one who sends without an end holds up no frame.
const MOST_MESSAGES: usize = 1024;
/// How many ticks the run waits before it says so. A late datagram is no news.
const SAYS_AFTER: u32 = 15;
/// How fast time goes for one who is ahead of the others. Nobody sees a tenth.
const SLOWER: f32 = 0.9;

impl Hello {
    /// Why peers that say `self` and `theirs` can't play together.
    fn differs(&self, theirs: &Hello) -> Option<String> {
        let (ours, header) = (&self.header, &theirs.header);
        let why = if theirs.protocol != self.protocol || header.build != ours.build {
            "runs another version of Kepler".to_owned()
        } else if theirs.project != self.project {
            // Somebody else wrote it, and it goes on the screen and into a terminal.
            let clean = theirs.project.chars().filter(|c| !c.is_control());
            let name: String = clean.take(40).collect();
            format!("plays `{name}`, and this one plays `{}`", self.project)
        } else if header.content != ours.content {
            "has other documents of the project".to_owned()
        } else if header.scripts != ours.scripts {
            "has other code in the project's blocks".to_owned()
        } else if theirs.players != self.players {
            let (theirs, ours) = (theirs.players, self.players);
            format!("counts {theirs} players, and this one counts {ours}")
        } else if theirs != self {
            "starts from another state of the project".to_owned()
        } else {
            return None;
        };
        Some(why)
    }
}

/// The way to one peer for a [`Session`]: to them through the relay, and from them the one message
/// that came.
struct Way<'a, T> {
    relay: &'a mut Peer<T>,
    to: PeerId,
    came: Option<Received>,
}

impl<T: Transport> Transport for Way<'_, T> {
    fn max_datagram(&self) -> usize {
        self.relay.max_datagram()
    }

    fn send(&mut self, channel: Channel, bytes: Vec<u8>) -> std::result::Result<(), SendError> {
        self.relay.send_to(self.to, channel, bytes)
    }

    fn receive(&mut self) -> Option<Received> {
        self.came.take()
    }
}

/// A project that peers run together, each in a [`Session`], through a relay.
pub struct Shared<T> {
    relay: Peer<T>,
    session: Session<Played>,
    hello: Hello,
    /// Of each number that a player can have, whether a hello came from it. One's own counts as
    /// come. Also of those past our count, who may count more players than we do.
    here: [bool; MAX_PLAYERS as usize],
    me: u32,
    seat: Option<String>,
    /// What the person holds.
    pad: Pad,
    /// How many ticks in a row the run has waited.
    waited: u32,
    over: Option<String>,
    /// The confirmed run, see [`Confirmed`].
    inputs: BTreeMap<u64, Vec<Input>>,
    ticks: u64,
    hash: u64,
    /// See [`Peers::news`].
    news: Vec<u64>,
    /// What each player held at the last confirmed tick, once one is.
    last: Vec<Option<Pad>>,
}

impl<T: Closes> Shared<T> {
    /// Joins `room` of the relay at the other end of `connection` as player `me` of `players`.
    ///
    /// # Errors
    /// If there can't be such a player, the project can't start, or the relay can't be told.
    pub fn new(
        show: &mut ProjectShow,
        connection: T,
        room: Room,
        (me, players): (u32, u32),
    ) -> Result<Self> {
        if players > MAX_PLAYERS {
            return Err(format!("at most {MAX_PLAYERS} players play").into());
        }
        let count = usize::try_from(players)?;
        let seats = seats(show.project(), players);
        let seat = seats.plays(me).map(str::to_owned);
        let given = (0..players).map(|seat| {
            let role = seats.role(seat).map(str::to_owned);
            Input::Seat(Seat { seat, role })
        });
        let given: Vec<Input> = given.collect();
        let mut game = show.start();
        for input in &given {
            game.input(input)?;
        }
        let hash = game.world().hash()?;
        let hello = Hello {
            protocol: PROTOCOL,
            project: show.project().name.clone(),
            header: game.runtime().header(),
            players,
            start: hash,
        };
        let config = Config::new(count, usize::try_from(me)?);
        let session = Session::new(game, config)?;
        // Only snapshots wait for what the connection hasn't written, and peers send none.
        let mut relay = Peer::join(connection, room, me, |_| 0)?;
        relay.send_to(ALL, Channel::Ordered, serde_json::to_vec(&hello)?)?;
        Ok(Self {
            relay,
            session,
            hello,
            here: std::array::from_fn(|player| player == config.me),
            me,
            seat,
            pad: Pad::new(),
            waited: 0,
            over: None,
            inputs: BTreeMap::from([(0, given)]),
            ticks: 0,
            hash,
            news: vec![],
            last: vec![None; count],
        })
    }

    fn end(&mut self, why: String) {
        self.over.get_or_insert(why);
    }

    /// Ends the run once a hash of another peer differs from ours.
    fn compare(&mut self) {
        if let Some(desync) = self.session.desync() {
            self.end(format!(
                "out of step with player {} at tick {}: the state hash is {:016x} here and {:016x} \
                 there",
                desync.peer, desync.tick, desync.mine, desync.theirs
            ));
        }
    }

    /// Whether every peer said that it plays the same.
    fn is_complete(&self) -> bool {
        self.players().iter().all(|here| *here)
    }

    /// Of each player, whether their hello came.
    fn players(&self) -> &[bool] {
        &self.here[..self.last.len()]
    }

    /// Takes a message of the peer with the id `from` in the room.
    fn take(&mut self, from: PeerId, received: Received) {
        let Some(player) = usize::try_from(from)
            .ok()
            .filter(|&p| from != self.me && p < self.here.len())
        else {
            // Somebody else in the room. No project has a player of that number, so whatever they
            // say costs nothing.
            return;
        };
        let plays = player < self.players().len();
        if received.channel == Channel::Datagram {
            // One who started earlier sends inputs already. They come again until we have them.
            if plays && self.is_complete() {
                let mut way = Way {
                    relay: &mut self.relay,
                    to: from,
                    came: Some(received),
                };
                self.session.receive(player, &mut way);
            }
            return;
        }
        if std::mem::replace(&mut self.here[player], true) {
            // Only the first hello counts.
            return;
        }
        // Who joined later didn't hear ours. Also one that plays something else learns why.
        let ours = serde_json::to_vec(&self.hello).expect("a hello is JSON");
        if let Err(e) = self.relay.send_to(from, Channel::Ordered, ours) {
            self.end(format!("can't send to the relay: {e}"));
        }
        if !plays {
            // Not one of ours, so they never stop us, at any moment: others of our count may have
            // started already. Our hello tells them why they can't play.
            return;
        }
        let theirs = Some(&received.bytes)
            .filter(|bytes| bytes.len() <= MOST_HELLO)
            .and_then(|bytes| serde_json::from_slice::<Hello>(bytes).ok());
        let why = match theirs {
            Some(theirs) => self.hello.differs(&theirs),
            None => Some("runs another version of Kepler".into()),
        };
        if let Some(why) = why {
            self.end(format!("player {from} {why}"));
        }
    }

    /// Writes down the ticks that were confirmed since the last call, as the runtime took them.
    fn write_down(&mut self) {
        let hashes = self.session.take_hashes().into_iter();
        self.news.extend(hashes.map(|(_, hash)| hash));
        for entry in self.session.take_entries() {
            for (player, pad) in entry.pads.into_iter().enumerate() {
                let pad: Pad = serde_json::from_value(pad).unwrap_or_default();
                let runtime = self.session.game().runtime();
                // The roles never change after the start, so now is as good as at that tick.
                let pad = Some(pad).filter(|pad| runtime.takes(player, pad));
                let pad = pad.unwrap_or_default();
                if (self.last[player].as_ref()).is_some_and(|last| same(last, &pad)) {
                    continue;
                }
                self.last[player] = Some(pad.clone());
                let player = u32::try_from(player).expect("at most MAX_PLAYERS");
                let input = Actions {
                    player,
                    values: pad,
                };
                self.inputs
                    .entry(entry.tick)
                    .or_default()
                    .push(input.into());
            }
            (self.ticks, self.hash) = (entry.tick + 1, entry.hash);
        }
    }
}

/// Whether two pads hold the same bits. `-0.0 == 0.0`, but a game can tell them apart.
fn same(a: &Pad, b: &Pad) -> bool {
    let bits = |pad: &Pad| -> Vec<(String, u64)> {
        let values = pad.iter();
        values.map(|(k, v)| (k.clone(), v.to_bits())).collect()
    };
    bits(a) == bits(b)
}

impl<T: Closes> Peers<Played> for Shared<T> {
    fn game(&self) -> &Played {
        self.session.game()
    }

    fn seat(&self) -> Option<(u32, String)> {
        Some((self.me, self.seat.clone()?))
    }

    fn input(&mut self, inputs: Vec<Input>) {
        for input in inputs {
            // Until the keys know their seat, they send for player 0.
            if let Input::Actions(actions) = input
                && actions.player == self.me
            {
                self.pad = actions.values;
            }
        }
    }

    fn receive(&mut self) {
        // Also once the run is over: who comes later still hears from us why we can't play, and
        // after a desync the others learn of it from our hashes.
        self.news.clear();
        // Asked first: what came before the close still counts.
        let is_closed = self.relay.get_ref().is_closed();
        for _ in 0..MOST_MESSAGES {
            let Some((from, received)) = self.relay.receive_from() else {
                break;
            };
            self.take(from, received);
        }
        // A hash that came late shows it with no tick in between.
        self.compare();
        if let Status::Refused(why) = self.relay.status() {
            self.end(format!("the relay refused us: {why}"));
        }
        if is_closed {
            self.end("the relay went away".into());
        }
    }

    fn pace(&self) -> f32 {
        if self.session.early() > 1 {
            SLOWER
        } else {
            1.0
        }
    }

    fn correct(&mut self) -> Result<bool> {
        if self.over.is_some() {
            return Ok(false);
        }
        Ok(self.session.correct()? > 0)
    }

    fn advance(&mut self) -> Result<bool> {
        if self.over.is_some() || !self.is_complete() {
            return Ok(false);
        }
        self.session.input(self.pad.clone());
        let advance = self.session.advance()?;
        self.write_down();
        self.waited = if advance.ran {
            0
        } else {
            self.waited.saturating_add(1)
        };
        self.compare();
        Ok(advance.ran)
    }

    fn send(&mut self) {
        if !self.is_complete() || (self.over.is_some() && self.session.desync().is_none()) {
            return;
        }
        for (player, to) in (0..self.players().len()).zip(0..) {
            if to == self.me {
                continue;
            }
            let mut way = Way {
                relay: &mut self.relay,
                to,
                came: None,
            };
            if let Err(e) = self.session.send(player, &mut way) {
                self.end(format!("can't send to player {to}: {e}"));
            }
        }
    }

    fn waits_for(&self) -> Option<String> {
        if self.over.is_some() {
            return None;
        }
        if self.relay.status() == Status::Joining {
            return Some("the relay".into());
        }
        let missing: Vec<String> = (self.players().iter().enumerate())
            .filter(|(_, here)| !**here)
            .map(|(player, _)| player.to_string())
            .collect();
        match missing.as_slice() {
            [] if self.waited < SAYS_AFTER => None,
            [] => Some(format!("player {}", self.session.waits_for()?)),
            [one] => Some(format!("player {one}")),
            [first @ .., last] => Some(format!("players {} and {last}", first.join(", "))),
        }
    }

    fn over(&self) -> Option<String> {
        self.over.clone()
    }

    fn news(&self) -> &[u64] {
        &self.news
    }

    fn confirmed(&self) -> Confirmed<'_, Input> {
        Confirmed {
            inputs: &self.inputs,
            ticks: self.ticks,
            hash: self.hash,
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) mod tests {
    use super::*;
    use crate::{
        drive::{Drive, neutral},
        join::tests::Sim,
        player::{Owner, Player},
        scene::{Pile, Scene, Throw},
        show::Controls,
    };
    use kepler_math::Vec3;
    use kepler_netsim::{Chance, Impairments, Network, Side};
    use kepler_relay::{Limits, Relay};
    use kepler_replay::Replay;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
        time::Duration,
    };

    pub const TICK: u64 = 16_667;
    pub const ROOM: Room = 9;

    /// A peer's end of a simulated network to the relay, which the test can close.
    pub struct End(Sim, Rc<Cell<bool>>);

    impl Transport for End {
        fn max_datagram(&self) -> usize {
            self.0.max_datagram()
        }

        fn send(&mut self, channel: Channel, bytes: Vec<u8>) -> std::result::Result<(), SendError> {
            self.0.send(channel, bytes)
        }

        fn receive(&mut self) -> Option<Received> {
            self.0.receive()
        }
    }

    impl Closes for End {
        fn is_closed(&self) -> bool {
            self.1.get()
        }
    }

    /// A relay, and the time on each way to it.
    pub struct Net {
        relay: Relay<Sim>,
        ways: Vec<Rc<RefCell<Network>>>,
        link: Impairments,
        now: u64,
        closed: Rc<Cell<bool>>,
    }

    impl Net {
        pub fn new(link: Impairments) -> Self {
            Self {
                relay: Relay::new(Limits::DEFAULT),
                ways: vec![],
                link,
                now: 0,
                closed: Rc::default(),
            }
        }

        /// A new connection to the relay.
        pub fn connect(&mut self) -> End {
            let seed = self.ways.len() as u64 + 5;
            let way = Rc::new(RefCell::new(Network::symmetric(seed, self.link)));
            way.borrow_mut().advance_to(self.now);
            self.ways.push(way.clone());
            self.relay.add(Sim(way.clone(), Side::B), self.now).unwrap();
            End(Sim(way, Side::A), self.closed.clone())
        }

        /// Time goes on by a tick, and the relay forwards each millisecond.
        pub fn tick(&mut self) {
            let end = self.now + TICK;
            while self.now < end {
                self.now = end.min(self.now + 1000);
                for way in &self.ways {
                    way.borrow_mut().advance_to(self.now);
                }
                self.relay.pump(self.now);
            }
        }

        /// A player of the neutral project, and its keys.
        pub fn player(&mut self, me: u32, players: u32) -> (Player<ProjectShow>, Drive) {
            let (mut show, drive) = neutral();
            let shared = Shared::new(&mut show, self.connect(), ROOM, (me, players)).unwrap();
            let player = Player::owned(show, Some(Owner::Peers(Box::new(shared))));
            (player, drive)
        }

        /// A peer that the test plays by hand.
        pub fn rogue(&mut self, me: PeerId) -> Peer<End> {
            let mut peer = Peer::join(self.connect(), ROOM, me, |_| 0).unwrap();
            self.tick();
            assert_eq!(peer.receive_from(), None);
            assert_eq!(peer.status(), Status::Joined);
            peer
        }
    }

    /// 100 ms from peer to peer, through the relay.
    pub const LAG: Impairments = Impairments {
        delay: 50_000,
        jitter: 4_000,
        loss: Chance::percent(1),
        ..Impairments::NONE
    };

    fn frame(player: &mut Player<ProjectShow>) {
        player.advance(Duration::from_micros(TICK)).unwrap();
    }

    fn confirmed(player: &Player<ProjectShow>) -> u64 {
        player.peers().unwrap().confirmed().ticks
    }

    fn news(player: &Player<ProjectShow>) -> &[u64] {
        player.peers().unwrap().news()
    }

    fn replay(player: &Player<ProjectShow>) -> Replay<Input> {
        Replay::from_bytes(&player.replay().unwrap()).unwrap()
    }

    /// Two players, 100 ms apart with jitter and loss, where the second comes a second later. The
    /// first has the keys of the pilot, the second pulls as the helper. Each tick has the same
    /// hash on both, in replays that play again to the state that each ran.
    #[test]
    fn two_players_end_with_equal_hashes_over_lag_and_loss() {
        let mut net = Net::new(LAG);
        let (mut a, mut drive) = net.player(0, 2);
        let mut b = None;
        let (mut seated, mut stalls) = (None, 0);
        let (mut ours, mut theirs) = (vec![], vec![]);
        for at in 0..660_u64 {
            net.tick();
            if at == 60 {
                assert_eq!((a.ticks(), a.replay().is_err()), (0, true));
                b = Some(net.player(1, 2).0);
            }
            crate::window::seat(&a, &mut drive, &mut seated);
            match at % 50 {
                5 => a.input(drive.key("Key.K", true)),
                15 => a.input(drive.key("Key.K", false)),
                _ => {}
            }
            let ran = a.ticks();
            frame(&mut a);
            ours.extend_from_slice(news(&a));
            stalls += u32::from(at > 300 && a.ticks() == ran);
            let Some(b) = &mut b else { continue };
            let pull = f64::from(u8::from(at % 50 > 30));
            let values = Pad::from([("Pull".to_owned(), pull)]);
            b.input(vec![Actions { player: 1, values }.into()]);
            frame(b);
            theirs.extend_from_slice(news(b));
        }
        let mut b = b.unwrap();
        assert_eq!(a.seat(), Some((0, "pilot".into())));
        assert_eq!(b.seat(), Some((1, "helper".into())));
        assert!(!a.watches() && a.is_owned() && !a.has_server());
        // Who was first slowed down, so neither runs ahead and waits at each late datagram.
        assert!(stalls < 60, "{stalls}");
        assert!(a.ticks().abs_diff(b.ticks()) < 4);
        for player in [&a, &b] {
            assert_eq!(player.peers().unwrap().over(), None);
            assert!(confirmed(player) > 450, "{}", confirmed(player));
            assert!(player.ticks() >= confirmed(player));
        }
        assert_eq!(ours.len() as u64, confirmed(&a));
        let both = ours.len().min(theirs.len());
        assert!(ours[..both] == theirs[..both]);
        // Each replay plays again to the hash of its player's last tick, or there is none.
        let (one, two) = (replay(&a), replay(&b));
        assert_eq!(one.header, two.header);
        assert!(one.hashes[..both] == two.hashes[..both]);
        // The pushes and the pulls came through: a run without them ends elsewhere.
        let offset = |player: &Player<ProjectShow>| {
            player.game().runtime().values("drift.offset").unwrap()[0]
        };
        assert!((offset(&a) - a.ticks() as f64).abs() > 20.0);

        // Nobody stops the time of the others, or starts again for them.
        let ticks = a.ticks();
        a.pause_or_go_on();
        a.step().unwrap();
        a.restart();
        assert!(!a.is_paused() && a.ticks() == ticks);

        // A window that is covered plays on, and one that stopped is waited for.
        let start = web_time::Instant::now();
        for at in 0..30_u32 {
            net.tick();
            b.hidden(start + Duration::from_micros(TICK) * at).unwrap();
            frame(&mut a);
        }
        assert!(a.ticks() > ticks + 20);
        for _ in 0..60 {
            net.tick();
            frame(&mut a);
        }
        let said = a.status();
        assert!(said.contains("waiting for player 1"), "{said}");
        assert_eq!(a.picture().tags.len(), 1);
    }

    /// Any number of players, such as three, and one of them with no keys at all.
    #[test]
    fn three_players_wait_for_each_other_and_agree() {
        let mut net = Net::new(Impairments::NONE);
        let (mut a, _) = net.player(0, 3);
        assert!(a.status().contains("waiting for the relay"));
        net.tick();
        frame(&mut a);
        let said = a.status();
        assert!(said.contains("waiting for players 1 and 2"), "{said}");
        let (mut b, _) = net.player(1, 3);
        for _ in 0..5 {
            net.tick();
            frame(&mut a);
            frame(&mut b);
        }
        let said = b.status();
        assert!(said.contains("waiting for player 2: the run starts"));
        assert_eq!(b.ticks(), 0);
        let (mut c, _) = net.player(2, 3);
        for _ in 0..60 {
            net.tick();
            for player in [&mut a, &mut b, &mut c] {
                frame(player);
            }
        }
        // The helper's role has no end of seats.
        assert_eq!(c.seat(), Some((2, "helper".into())));
        let all = [&a, &b, &c].map(confirmed).into_iter().min().unwrap();
        assert!(all > 40, "{all}");
        let [a, b, c] = [a, b, c].map(|player| replay(&player).hashes);
        let all = usize::try_from(all).unwrap();
        assert!(a[..all] == b[..all] && a[..all] == c[..all]);
    }

    /// The camera of the second player's role frames two things. It does from the first frame on,
    /// while the run still waits, and goes along as they move, also in a guess.
    #[test]
    fn a_shared_run_is_filmed_with_the_framing_camera_of_the_seat() {
        use crate::drive::tests::{project, show};
        let mut project = project(true);
        project.cameras.push(kepler_project::Camera {
            name: "both".into(),
            follow: None,
            frame: Some(kepler_project::Frame {
                names: vec!["thing-1".into(), "thing-2".into()],
                distance: [2.0, 100.0],
                margin: 1.0,
            }),
            controls: vec![],
            ..project.cameras[0].clone()
        });
        let helper = project.roles.iter_mut().find(|role| role.name == "helper");
        helper.unwrap().camera = Some("both".into());
        let mut net = Net::new(Impairments::NONE);
        let mut player = |me| {
            let mut show = show(project.clone());
            let mut drive = Drive::new(show.project());
            let shared = Shared::new(&mut show, net.connect(), ROOM, (me, 2)).unwrap();
            let player = Player::owned(show, Some(Owner::Peers(Box::new(shared))));
            crate::window::seat(&player, &mut drive, &mut None);
            crate::window::arrive(&player, &mut drive);
            (player, drive)
        };
        let ((mut a, _), (mut b, mut drive)) = (player(0), player(1));
        // The pilot has the first camera, which follows one.
        assert!(a.picture().framed.is_empty() && a.picture().focus.is_some());
        let middle = |player: &Player<ProjectShow>| {
            let framed = player.picture().framed;
            assert_eq!(framed.len(), 2, "{framed:?}");
            framed[0].lerp(framed[1], 0.5)
        };
        assert_eq!(b.ticks(), 0);
        let start = middle(&b);
        assert!((drive.view().target - start).length() < 1e-3);
        for _ in 0..60 {
            net.tick();
            frame(&mut a);
            frame(&mut b);
            let picture = b.picture();
            picture.film(&mut drive, Duration::from_micros(TICK));
        }
        assert!(b.ticks() > 40);
        let end = middle(&b);
        // One of them falls. The camera eases after it, and comes to rest right at the middle.
        let target = drive.view().target;
        let (left, way) = ((target - end).length(), (start - end).length());
        assert!(way > 1.0 && left < 0.8 * way, "{target:?} {end:?}");
        b.picture().aim(&mut drive, Duration::MAX);
        assert!((drive.view().target - end).length() < 1e-3);
    }

    #[test]
    fn a_player_alone_in_the_count_runs_at_once() {
        let mut net = Net::new(Impairments::NONE);
        let (mut a, _) = net.player(0, 1);
        for _ in 0..30 {
            net.tick();
            frame(&mut a);
        }
        assert!(confirmed(&a) > 25);
        assert!(!a.status().contains('|') && a.picture().tags.is_empty());
        assert_eq!(replay(&a).last(), confirmed(&a));
    }

    #[test]
    fn a_player_that_cant_be_is_refused() {
        let mut net = Net::new(Impairments::NONE);
        for (me, players, why) in [
            (2, 2, "one of the players"),
            (0, 0, "one of the players"),
            (0, 17, "at most 16"),
        ] {
            let (mut show, _) = neutral();
            let refused = Shared::new(&mut show, net.connect(), ROOM, (me, players));
            let said = refused.err().unwrap().to_string();
            assert!(said.contains(why), "{said}");
        }
    }

    /// The reason that the first player gives once it stopped.
    fn stopped(net: &mut Net, player: &mut Player<ProjectShow>) -> String {
        for _ in 0..20 {
            net.tick();
            frame(player);
        }
        let why = player.peers().unwrap().over().expect("a run that stopped");
        assert!(player.status().contains(&why));
        assert!(player.peers().unwrap().waits_for().is_none());
        // It stays so, and shows it.
        let ticks = player.ticks();
        frame(player);
        assert_eq!(player.ticks(), ticks);
        assert_eq!(player.picture().tags.len(), 1);
        why
    }

    #[test]
    fn the_relay_s_refusal_and_end_are_said() {
        let mut net = Net::new(Impairments::NONE);
        let (_first, _) = net.player(0, 2);
        net.tick();
        let (mut second, _) = net.player(0, 2);
        let why = stopped(&mut net, &mut second);
        assert!(
            why.contains("another peer of the room has this id"),
            "{why}"
        );

        let mut net = Net::new(Impairments::NONE);
        let (mut a, _) = net.player(0, 2);
        net.closed.set(true);
        assert_eq!(stopped(&mut net, &mut a), "the relay went away");

        // Without a window, it is the error that the program ends with.
        let (a, drive) = net.player(0, 2);
        let said = crate::hashes::shared(a, drive, &[], 9).unwrap_err();
        assert_eq!(said.to_string(), "the relay went away");
    }

    /// Only a shared run goes on where nobody sees it.
    #[test]
    fn a_run_of_one_s_own_rests_while_it_is_hidden() {
        let (show, drive) = neutral();
        let mut player = Player::new(show);
        let start = web_time::Instant::now();
        for at in 0..30_u32 {
            let now = start + Duration::from_micros(TICK) * at;
            player.hidden(now).unwrap();
        }
        assert_eq!(player.ticks(), 0);
        let said = crate::hashes::shared(player, drive, &[], 9).unwrap_err();
        assert_eq!(said.to_string(), "nobody shares this run");
    }

    fn hello() -> Hello {
        let header = Header {
            build: 1,
            content: 2,
            scripts: 3,
            seed: 4,
        };
        Hello {
            protocol: PROTOCOL,
            project: "ours".into(),
            header,
            players: 2,
            start: 5,
        }
    }

    #[test]
    fn a_hello_says_what_differs() {
        let ours = hello();
        assert_eq!(ours.differs(&ours), None);
        let with = |change: fn(&mut Hello)| {
            let mut theirs = hello();
            change(&mut theirs);
            ours.differs(&theirs).unwrap()
        };
        for (said, why) in [
            (with(|h| h.protocol = 2), "another version"),
            (with(|h| h.header.build = 9), "another version"),
            (with(|h| h.header.content = 9), "other documents"),
            (with(|h| h.header.scripts = 9), "other code"),
            (with(|h| h.header.seed = 9), "another state"),
            (with(|h| h.start = 9), "another state"),
            (with(|h| h.players = 3), "counts 3 players"),
        ] {
            assert!(said.contains(why), "{said}");
        }
        // A name from elsewhere goes to the screen short, and with nothing that a terminal obeys.
        let said = with(|h| h.project = format!("\u{1b}[2J{}", "x".repeat(900)));
        assert_eq!(
            said,
            format!("plays `[2J{}`, and this one plays `ours`", "x".repeat(37))
        );
    }

    /// A player past our count says hello too. They stop and say that the counts differ, whoever
    /// came first, and we go on. Two who are in each other's count both stop. Strangers and what
    /// they say cost a fixed amount.
    #[test]
    fn players_who_count_differently_say_so() {
        let why = |player: &Player<ProjectShow>| player.peers().unwrap().over();
        for is_first in [true, false] {
            let mut net = Net::new(Impairments::NONE);
            let (mut two, mut three) = if is_first {
                let (two, _) = net.player(0, 2);
                net.tick();
                (two, net.player(2, 3).0)
            } else {
                let (three, _) = net.player(2, 3);
                net.tick();
                (net.player(0, 2).0, three)
            };
            for _ in 0..5 {
                net.tick();
                frame(&mut two);
                frame(&mut three);
            }
            assert_eq!(why(&two), None);
            let said = why(&three).unwrap();
            assert_eq!(said, "player 0 counts 2 players, and this one counts 3");
            // One in our count, who counts three too.
            let (mut late, _) = net.player(1, 3);
            for _ in 0..5 {
                net.tick();
                frame(&mut two);
                frame(&mut late);
            }
            let said = why(&two).unwrap();
            assert_eq!(said, "player 1 counts 3 players, and this one counts 2");
            let said = why(&late).unwrap();
            assert_eq!(said, "player 0 counts 2 players, and this one counts 3");
        }

        let mut net = Net::new(Impairments::NONE);
        let ((mut a, _), (mut b, _)) = (net.player(0, 2), net.player(1, 2));
        let hello = serde_json::to_vec(&neutral_hello()).unwrap();
        // One beyond our count who says the same as we do, and ones that say nothing of use.
        // Their own hellos go out before the others come.
        for _ in 0..3 {
            net.tick();
            frame(&mut a);
            frame(&mut b);
        }
        let mut same = net.rogue(5);
        same.send_to(ALL, Channel::Ordered, b"?".to_vec()).unwrap();
        for id in 16..26 {
            let mut stranger = net.rogue(id);
            stranger
                .send_to(ALL, Channel::Ordered, hello.clone())
                .unwrap();
            net.tick();
            frame(&mut a);
            frame(&mut b);
            assert_eq!(stranger.receive_from(), None, "no answer");
        }
        let (mut three, _) = net.player(2, 3);
        for _ in 0..30 {
            net.tick();
            for player in [&mut a, &mut b, &mut three] {
                frame(player);
            }
        }
        assert!(why(&three).unwrap().contains("counts 2 players"));
        assert_eq!((why(&a), why(&b)), (None, None), "they go on");
        assert!(confirmed(&a) > 25);
        // Each of the two answered once.
        for _ in 0..3 {
            same.send_to(ALL, Channel::Ordered, hello.clone()).unwrap();
            net.tick();
            frame(&mut a);
            frame(&mut b);
        }
        net.tick();
        let from: Vec<PeerId> = std::iter::from_fn(|| same.receive_from())
            .map(|(from, _)| from)
            .collect();
        for player in [0, 1] {
            assert_eq!(
                from.iter().filter(|id| **id == player).count(),
                1,
                "{from:?}"
            );
        }
    }

    /// The third comes before, between or after the two who expect two, and each hears the others
    /// at another time: the two always play, and the third always stops.
    #[test]
    fn a_hello_past_the_count_stops_nobody_else_at_any_moment() {
        let orders = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        // How many ticks lie between two who come, and who takes longer to hear the first hellos.
        for (order, apart, slow) in orders
            .into_iter()
            .flat_map(|order| (0..3).map(move |apart| (order, apart)))
            .flat_map(|(order, apart)| (0..3).map(move |slow| (order, apart, slow)))
        {
            let mut net = Net::new(Impairments::NONE);
            let mut players = BTreeMap::new();
            for at in 0..60 {
                if let Some(&me) = order.get(players.len())
                    && at >= players.len() * apart
                {
                    let count = if me == 2 { 3 } else { 2 };
                    players.insert(me, net.player(me, count).0);
                }
                net.tick();
                for (me, player) in &mut players {
                    if *me != slow || at > 8 {
                        frame(player);
                    }
                }
            }
            let over = |me| players[&me].peers().unwrap().over();
            let case = format!("{order:?}, {apart} ticks apart, {slow} is slow");
            assert_eq!((over(0), over(1)), (None, None), "{case}");
            assert!(confirmed(&players[&0]) > 20, "{case}");
            assert!(over(2).unwrap().contains("counts 2 players"), "{case}");
        }
    }

    /// Everybody plays a project without roles, and the keys send all its actions: alone, as a
    /// peer, and joined to a server or a host, which give a seat with an empty role.
    #[test]
    fn a_project_without_roles_is_played_by_all() {
        use crate::drive::tests::{project, show};
        let mut project = project(false);
        project.roles.clear();
        let mut net = Net::new(Impairments::NONE);
        let mut player = |me| {
            let mut show = show(project.clone());
            let mut drive = Drive::new(show.project());
            let shared = Shared::new(&mut show, net.connect(), ROOM, (me, 2)).unwrap();
            let player = Player::owned(show, Some(Owner::Peers(Box::new(shared))));
            crate::window::seat(&player, &mut drive, &mut None);
            (player, drive)
        };
        let (mut a, mut b) = (player(0), player(1));
        for (me, (player, drive)) in (0..).zip([&mut a, &mut b]) {
            assert!(!player.watches());
            assert_eq!(player.seat(), Some((me, String::new())));
            player.input(drive.key("Key.K", true));
        }
        for _ in 0..30 {
            net.tick();
            frame(&mut a.0);
            frame(&mut b.0);
        }
        // One by itself and one from each player, at each tick but the first two.
        let offset = |player: &Player<ProjectShow>| {
            player.game().runtime().values("drift.offset").unwrap()[0]
        };
        let ticks = a.0.ticks() as f64;
        assert!(ticks > 20.0);
        assert_eq!(offset(&a.0), 3.0 * ticks - 4.0);
        assert_eq!(offset(&b.0), 3.0 * b.0.ticks() as f64 - 4.0);

        let mut alone = Player::new(show(project.clone()));
        let mut drive = Drive::new(&project);
        alone.input(drive.key("Key.K", true));
        for _ in 0..10 {
            alone.step().unwrap();
        }
        assert_eq!(offset(&alone), 20.0);
        let seat = crate::join::seat_of(b"seat 1 ");
        assert_eq!(seat, Some((1, String::new())));
        // Who watches sends nothing, also without roles.
        drive.watch();
        assert!(drive.key("Key.K", true).iter().all(|input| {
            !matches!(input, Input::Actions(actions) if actions.values.contains_key("Push"))
        }));
    }

    /// The hello that a peer of the neutral project for two players expects.
    pub fn neutral_hello() -> Hello {
        let mut net = Net::new(Impairments::NONE);
        let (mut show, _) = neutral();
        let shared = Shared::new(&mut show, net.connect(), ROOM, (1, 2)).unwrap();
        shared.hello
    }

    /// One who plays another project, and one who sends something that is no hello. Both hear what
    /// this peer plays, so that they can say it too.
    #[test]
    fn a_peer_with_another_project_is_refused() {
        let other = Hello {
            project: "other".into(),
            ..neutral_hello()
        };
        let other = serde_json::to_vec(&other).unwrap();
        for (said, why) in [
            (other, "player 1 plays `other`, and this one plays"),
            (b"hi".to_vec(), "player 1 runs another version of Kepler"),
            (vec![b' '; 5000], "player 1 runs another version of Kepler"),
        ] {
            let mut net = Net::new(Impairments::NONE);
            let (mut a, _) = net.player(0, 2);
            net.tick();
            let mut b = net.rogue(1);
            b.send_to(0, Channel::Ordered, said).unwrap();
            let got = stopped(&mut net, &mut a);
            assert!(got.starts_with(why), "{got}");
            let (from, heard) = b.receive_from().unwrap();
            let heard: Hello = serde_json::from_slice(&heard.bytes).unwrap();
            assert_eq!((from, heard), (0, neutral_hello()));
        }
    }

    /// A peer that says hello and then sends whatever it likes: others of the room, noise, pads
    /// that its role refuses or that no action has. The run goes on. A wrong hash ends it, with
    /// both hashes and the tick.
    #[test]
    fn a_rogue_peer_can_only_end_the_run() {
        let mut net = Net::new(Impairments::NONE);
        let (mut a, _) = net.player(0, 2);
        net.tick();
        let (mut b, mut stranger) = (net.rogue(1), net.rogue(70));
        let hello = serde_json::to_vec(&neutral_hello()).unwrap();
        // Inputs before the hello, which are dropped.
        b.send_to(0, Channel::Datagram, b"early".to_vec()).unwrap();
        b.send_to(0, Channel::Ordered, hello).unwrap();
        let mut hashes = vec![];
        for tick in 0..60_u64 {
            net.tick();
            stranger
                .send_to(0, Channel::Ordered, b"I play too".to_vec())
                .unwrap();
            if tick % 20 == 0 {
                b.send_to(0, Channel::Ordered, vec![7; 70_000]).unwrap();
            }
            b.send_to(0, Channel::Datagram, vec![0xff; 900]).unwrap();
            let pad = match tick % 3 {
                0 => r#"{"Push":1.0}"#,
                1 => r#"{"Nothing":1.0}"#,
                _ => r#"{"Pull":-0.0}"#,
            };
            let first = tick + 2;
            let packet = format!(
                r#"{{"from":1,"ack":{tick},"first":{first},"pads":[{pad}],"lead":-9223372036854775808}}"#
            );
            b.send_to(0, Channel::Datagram, packet.into_bytes())
                .unwrap();
            frame(&mut a);
            hashes.extend_from_slice(news(&a));
        }
        assert_eq!(a.peers().unwrap().over(), None);
        assert!(confirmed(&a) > 40, "{}", confirmed(&a));
        // What the runtime refused isn't in the replay, or it wouldn't play again.
        let replay = replay(&a);
        let named = |name: &str| {
            replay.inputs.iter().any(|timed| match &timed.input {
                Input::Actions(actions) => actions.player == 1 && actions.values.contains_key(name),
                Input::Seat(_) => false,
            })
        };
        assert!(named("Pull") && !named("Push") && !named("Nothing"));
        let wrong = r#"{"from":1,"ack":0,"first":62,"pads":[],"hashes":[[10,1]]}"#;
        b.send_to(0, Channel::Datagram, wrong.as_bytes().to_vec())
            .unwrap();
        let why = stopped(&mut net, &mut a);
        let want = format!(
            "out of step with player 1 at tick 10: the state hash is {:016x} here and \
             0000000000000001 there",
            hashes[10]
        );
        assert_eq!(why, want);
    }

    #[test]
    fn pads_with_other_bits_differ() {
        let pad = |value: f64| Pad::from([("Push".to_owned(), value)]);
        assert!(same(&pad(0.0), &pad(0.0)));
        assert!(!same(&pad(0.0), &pad(-0.0)));
        assert!(!same(&pad(0.0), &Pad::new()));
    }

    /// Peers of a scene with one ball. From tick 20 to 30 the run waits, and at tick 40 a guess
    /// turns out wrong: the ball flew half a metre to the side.
    struct Scripted {
        guess: Scene,
        real: Scene,
        calls: u64,
        wrong: bool,
    }

    impl Scripted {
        const SIDE: f32 = 0.5;

        fn new() -> Self {
            let scene = |x: f32| {
                let mut scene = Scene::new(0);
                let throw = Throw {
                    from: Vec3::new(x, 30.0, 20.0),
                    velocity: Vec3::new(0.0, 0.0, -6.0),
                };
                scene.input(&throw).unwrap();
                scene.tick().unwrap();
                scene
            };
            Self {
                guess: scene(0.0),
                real: scene(Self::SIDE),
                calls: 0,
                wrong: false,
            }
        }
    }

    impl Peers<Scene> for Scripted {
        fn game(&self) -> &Scene {
            if self.wrong { &self.real } else { &self.guess }
        }
        fn seat(&self) -> Option<(u32, String)> {
            None
        }
        fn input(&mut self, _: Vec<Throw>) {}
        fn receive(&mut self) {}
        fn pace(&self) -> f32 {
            1.0
        }
        fn correct(&mut self) -> Result<bool> {
            Ok(self.calls == 40 && !std::mem::replace(&mut self.wrong, true))
        }
        fn advance(&mut self) -> Result<bool> {
            self.calls += 1;
            if (20..30).contains(&self.calls) {
                return Ok(false);
            }
            self.guess.tick()?;
            self.real.tick()?;
            Ok(true)
        }
        fn send(&mut self) {}
        fn waits_for(&self) -> Option<String> {
            None
        }
        fn over(&self) -> Option<String> {
            None
        }
        fn news(&self) -> &[u64] {
            &[]
        }
        fn confirmed(&self) -> Confirmed<'_, Throw> {
            unreachable!("nothing asks")
        }
    }

    /// At 144 frames a second, the ball goes on its way without a jump: neither when the run
    /// waits and goes on, nor when a correction puts it half a metre to the side.
    #[test]
    fn a_correction_moves_the_picture_a_step_a_frame() {
        let peers = Scripted::new();
        let mut player = Player::owned(
            Pile { bodies: 0 },
            Some(Owner::Peers(Box::new(peers) as Box<dyn Peers<Scene>>)),
        );
        let at = |player: &Player<Pile>| player.picture().things.last().unwrap().at.position;
        let mut last = at(&player);
        let mut moved = vec![];
        for _ in 0..200 {
            player.advance(Duration::from_micros(6_944)).unwrap();
            let now = at(&player);
            let way = now - last;
            // It falls and flies on at up to some 13 m/s, and never back.
            assert!(way.length() < 0.16, "{way:?}");
            assert!(way.y <= 1e-4 && way.z <= 1e-4, "{way:?}");
            assert!((-1e-4..=0.051).contains(&way.x), "{way:?}");
            moved.push(way.x);
            last = now;
        }
        assert!((last.x - Scripted::SIDE).abs() < 1e-3, "{last:?}");
        assert!(moved.iter().filter(|x| **x > 1e-3).count() > 8);
    }
}
