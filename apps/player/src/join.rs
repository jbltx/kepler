//! A run that a server owns, such as `kepler serve-game`: the player joins it by its address and
//! the SHA-256 of its certificate, over the WebTransport of `kepler-wire`. It shows the server's
//! snapshots and sends the person's inputs, unless the server says that the person watches. While
//! the person drives, the player runs the game ahead of the snapshots with the person's own inputs,
//! up to the tick that an input sent now arrives in time for, so that the hero moves on the frame of
//! the key. Each snapshot confirms that prediction, or the player restores it and runs its own
//! inputs again (see [`Player`](crate::player::Player)).

use kepler_wire::{Client, ClientEvent, Time, Transport};
use serde::Serialize;
use std::collections::VecDeque;
use web_time::Instant;

/// The way to a server.
pub trait Server<I> {
    /// To the server, for `tick` or the tick that it runs next, whichever is later. Returns the
    /// tick that they went to, if they went.
    fn send(&mut self, inputs: Vec<I>, tick: Option<u64>) -> Option<u64>;

    /// To the server for `tick` itself, as what the person holds then, though an input already
    /// went to a later tick. The server of a project takes the last input of a tick, so the player
    /// can send held keys ahead, and send a key that changes again for each tick it sent them for.
    /// Returns the tick that they went to, if they went.
    fn hold(&mut self, inputs: Vec<I>, tick: u64) -> Option<u64> {
        self.send(inputs, Some(tick))
    }

    /// The state of the newest snapshot that came since the last call, if one did.
    fn newest(&mut self) -> Option<Vec<u8>>;

    /// Why the run can't be followed any more, once it can't.
    fn over(&self) -> Option<String>;

    /// Whether the server said that this player watches, so that somebody else drives.
    fn watches(&self) -> bool {
        false
    }

    /// The tick that an input sent now arrives in time for, while this player drives. The player
    /// runs its game up to it. `None` while it watches or doesn't know the server's tick yet: then
    /// the player only shows the snapshots.
    fn ahead(&mut self) -> Option<u64> {
        None
    }

    /// The player's number in the project's actions and its role, once the server of a project
    /// gave it a seat.
    fn seat(&self) -> Option<(u32, String)> {
        None
    }
}

/// A connection that knows when it closed.
pub trait Closes: Transport {
    fn is_closed(&self) -> bool;
}

#[cfg(not(target_arch = "wasm32"))]
impl Closes for kepler_wire::socket::Connection {
    fn is_closed(&self) -> bool {
        kepler_wire::socket::Connection::is_closed(self)
    }
}

#[cfg(target_arch = "wasm32")]
impl Closes for kepler_wire::browser::Connection {
    fn is_closed(&self) -> bool {
        kepler_wire::browser::Connection::is_closed(self)
    }
}

/// How many ticks ahead of the server's clock an input goes before the first snapshot came.
const LEAD: u64 = 2;

/// What the server sends reliably to a player that watches, and to one that drives again, such as
/// `kepler serve-game` when the driver left. A player that watches sends no inputs.
pub const WATCH: &[u8] = b"watch";
pub const DRIVE: &[u8] = b"drive";
/// As `kepler serve-game <project>`: a player asks reliably for a seat with this and `person`, and
/// the server answers with [`SEAT`], its number and its role, such as `seat 0 pilot`, or with
/// [`WATCH`] if no role of the project takes it.
// The page loads no project yet, so it asks for no seat.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub const TAKE: &str = "take ";
pub const SEAT: &str = "seat ";

/// The number and the role of a [`SEAT`] answer, if `bytes` is one.
fn seat_of(bytes: &[u8]) -> Option<(u32, String)> {
    let (number, role) = std::str::from_utf8(bytes)
        .ok()?
        .strip_prefix(SEAT)?
        .split_once(' ')?;
    Some((number.parse().ok()?, role.to_owned()))
}

/// How long a snapshot counts for the estimate of the server's tick, in microseconds. Long enough
/// for several that came without delay, short enough to follow a server that fell behind.
const WINDOW: Time = 1_000_000;
/// Ticks that an input goes ahead on top of the round trip and the jitter, for the time between
/// two frames of the client and the rounding.
const MARGIN: u64 = 2;
/// The most ticks an input goes ahead, below the server's limit for an early one.
const MOST_LEAD: u64 = 90;

/// The server's tick as its snapshots show it. The server's own clock isn't enough: its tick
/// falls behind that clock when it stalls, and runs in bursts when it catches up.
#[derive(Debug)]
pub struct Ticks {
    tick_micros: u64,
    /// When each recent snapshot arrived on the client's clock, and how far its tick was ahead of
    /// that time: the tick in microseconds minus the arrival.
    heard: VecDeque<(Time, i128)>,
}

impl Ticks {
    #[must_use]
    pub fn new(tick_micros: u32) -> Self {
        Ticks {
            tick_micros: u64::from(tick_micros.max(1)),
            heard: VecDeque::new(),
        }
    }

    /// A snapshot of the server's `tick` arrived `now`.
    pub fn heard(&mut self, tick: u64, now: Time) {
        let ahead = i128::from(tick) * i128::from(self.tick_micros) - i128::from(now);
        self.heard.push_back((now, ahead));
        // The newest stays, so that a server that went quiet is still followed.
        while self.heard.len() > 1
            && self
                .heard
                .front()
                .is_some_and(|(at, _)| at.saturating_add(WINDOW) < now)
        {
            self.heard.pop_front();
        }
    }

    /// The tick for an input made `now`, which arrives before the server runs it: the server's
    /// tick as the least delayed snapshot shows it, then a `round_trip` for the way of that
    /// snapshot and of the input, the spread of the arrivals for the jitter, and a margin. None
    /// before the first snapshot.
    #[must_use]
    pub fn input_tick(&self, now: Time, round_trip: Time) -> Option<u64> {
        let ahead = self.heard.iter().map(|(_, ahead)| *ahead).max()?;
        let behind = self.heard.iter().map(|(_, ahead)| *ahead).min()?;
        let seen = (i128::from(now) + ahead).max(0) / i128::from(self.tick_micros);
        let way = i128::from(round_trip) + (ahead - behind);
        let lead =
            (way.div_euclid(i128::from(self.tick_micros)) + 1).min(i128::from(MOST_LEAD - MARGIN));
        u64::try_from(seen + lead + i128::from(MARGIN)).ok()
    }
}

/// Where the lines of `--trace` go.
type Write = Box<dyn FnMut(&str)>;

/// The client's side of `kepler-wire` over a real connection.
pub struct Remote<T> {
    client: Client,
    connection: T,
    /// The client's clock, in microseconds.
    clock: Box<dyn Fn() -> Time>,
    over: Option<String>,
    /// From the first snapshot on.
    ticks: Option<Ticks>,
    /// Whether the server said that this player watches.
    watches: bool,
    /// What it asks the server reliably once welcomed, such as [`TAKE`] for a seat.
    asks: Option<Vec<u8>>,
    /// The seat that the server gave it, see [`Server::seat`].
    seat: Option<(u32, String)>,
    /// The tick of the last input. The next never goes earlier, though the estimate may drop:
    /// a release that the server ran before its press would leave the key held.
    last_tick: u64,
    /// With `--trace`: what it measures, and where its lines go.
    trace: Option<(crate::trace::Trace, Write)>,
}

impl<T: Closes> Remote<T> {
    /// Says hello to the server on a connection that is open.
    ///
    /// # Errors
    /// If the connection refuses the hello.
    pub fn join(mut connection: T) -> crate::Result<Self> {
        let mut client = Client::new();
        client.join(&mut connection, 0)?;
        let start = Instant::now();
        Ok(Remote {
            client,
            connection,
            clock: Box::new(move || u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX)),
            over: None,
            ticks: None,
            watches: false,
            asks: None,
            seat: None,
            last_tick: 0,
            trace: None,
        })
    }

    /// Says hello to the server of a project, such as `kepler serve-game <project>`, and asks it
    /// for a seat as a person once welcomed. It watches until the server gives it a role.
    ///
    /// # Errors
    /// If the connection refuses the hello.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn take_seat(connection: T) -> crate::Result<Self> {
        let mut remote = Self::join(connection)?;
        remote.asks = Some(format!("{TAKE}person").into_bytes());
        remote.watches = true;
        Ok(remote)
    }

    /// Measures the delay of the inputs and the frame time, and hands `write` a line about them
    /// every few seconds, such as to stderr.
    #[must_use]
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    // The page writes no trace: only `--trace` of the native player does.
    pub fn traced(mut self, write: impl FnMut(&str) + 'static) -> Self {
        self.trace = Some((
            crate::trace::Trace::new(crate::trace::EVERY),
            Box::new(write),
        ));
        self
    }

    /// The connection, such as to wait on it.
    #[cfg(test)]
    pub fn connection(&mut self) -> &mut T {
        &mut self.connection
    }

    /// The same, on another clock, such as the time of a simulated network.
    #[cfg(test)]
    pub fn with_clock(mut self, clock: impl Fn() -> Time + 'static) -> Self {
        self.clock = Box::new(clock);
        self
    }

    fn now(&self) -> Time {
        (self.clock)()
    }

    fn end(&mut self, why: String) {
        self.over.get_or_insert(why);
    }
}

impl<T: Closes> Remote<T> {
    /// As [`Server::send`] for the tick that the server runs next, at the client's time `now`.
    #[cfg_attr(not(test), allow(dead_code))]
    fn send_at<I: Serialize>(&mut self, inputs: &[I], now: Time) -> Option<u64> {
        self.send_for(inputs, None, now)
    }

    /// As [`Server::send`], at the client's time `now`.
    fn send_for<I: Serialize>(&mut self, inputs: &[I], at: Option<u64>, now: Time) -> Option<u64> {
        if self.watches {
            return None;
        }
        let Some(clock) = self.client.clock() else {
            // Before the welcome, a key does nothing.
            return None;
        };
        // The player's game may still catch up with the server's tick, and an input for a tick
        // that the server ran is refused.
        let tick = self
            .ticks
            .as_ref()
            .and_then(|ticks| ticks.input_tick(now, clock.round_trip()))
            .unwrap_or_else(|| clock.server_tick(now) + LEAD)
            .max(at.unwrap_or(0))
            .max(self.last_tick);
        self.last_tick = tick;
        self.queue(inputs, tick, now)
    }

    /// As [`Server::hold`], at the client's time `now`. It doesn't move
    /// [`last_tick`](Self::last_tick): the player sends a change again for each later tick that
    /// held keys went to, so the server never ends on a press after its release.
    fn hold_at<I: Serialize>(&mut self, inputs: &[I], tick: u64, now: Time) -> Option<u64> {
        if self.watches || self.client.clock().is_none() {
            return None;
        }
        self.queue(inputs, tick, now)
    }

    /// Queues `inputs` for `tick`, and sends what the server doesn't have yet.
    fn queue<I: Serialize>(&mut self, inputs: &[I], tick: u64, now: Time) -> Option<u64> {
        for input in inputs {
            let bytes = serde_json::to_vec(input).expect("inputs are JSON");
            if let Err(e) = self.client.input(tick, bytes) {
                self.end(format!("can't send an input: {e}"));
                return None;
            }
            if let Some((trace, _)) = &mut self.trace {
                trace.sent(tick, self.client.newest(), now);
            }
        }
        if let Err(e) = self.client.send(&mut self.connection, now) {
            self.end(format!("can't send to the server: {e}"));
        }
        Some(tick)
    }

    /// As [`Server::ahead`], at the client's time `now`.
    fn ahead_at(&self, now: Time) -> Option<u64> {
        if self.watches || self.over.is_some() {
            return None;
        }
        let round_trip = self.client.clock()?.round_trip();
        // Not the tick of the last input: the player sends them for the tick it runs next, so that
        // would let frequent inputs push the player ahead of the server.
        self.ticks.as_ref()?.input_tick(now, round_trip)
    }

    /// As [`Server::newest`], at the client's time `now`.
    fn newest_at(&mut self, now: Time) -> Option<Vec<u8>> {
        if self.over.is_some() {
            return None;
        }
        if let Some((trace, _)) = &mut self.trace {
            trace.frame(now);
        }
        let mut newest = None;
        for event in self.client.receive(&mut self.connection, now) {
            match event {
                ClientEvent::Snapshot(rebuilt) => {
                    if let Some(clock) = self.client.clock() {
                        let tick_micros = clock.tick_micros();
                        let ticks = self.ticks.get_or_insert_with(|| Ticks::new(tick_micros));
                        ticks.heard(rebuilt.tick(), now);
                    }
                    if let Some((trace, _)) = &mut self.trace {
                        trace.shown(rebuilt.tick(), self.client.pending(), now);
                    }
                    let state = rebuilt.snapshot().to_vec();
                    if let Err(e) = self.client.keep(&mut self.connection, rebuilt) {
                        self.end(format!("can't answer the server: {e}"));
                    }
                    newest = Some(state);
                }
                ClientEvent::Reliable(bytes) if bytes == WATCH => self.watches = true,
                ClientEvent::Reliable(bytes) if bytes == DRIVE => self.watches = false,
                ClientEvent::Reliable(bytes) => {
                    if let Some(seat) = seat_of(&bytes) {
                        self.seat = Some(seat);
                        self.watches = false;
                    }
                }
                ClientEvent::Welcome(_) => {
                    if let Some(ask) = self.asks.take()
                        && let Err(e) = self.client.send_reliable(&mut self.connection, ask)
                    {
                        self.end(format!("can't ask the server for a seat: {e}"));
                    }
                }
                ClientEvent::Refused(why) => self.end(format!("the server refused us: {why:?}")),
                ClientEvent::Dropped(_) => {}
            }
        }
        // The pings keep the clock right, and the inputs go again until the server has them.
        if self.client.welcome().is_some()
            && let Err(e) = self.client.send(&mut self.connection, now)
        {
            self.end(format!("can't send to the server: {e}"));
        }
        if self.connection.is_closed() {
            self.end("the server went away".into());
        }
        if let Some((trace, write)) = &mut self.trace
            && let Some(line) = trace.due(now)
        {
            write(&line);
        }
        newest
    }
}

impl<T: Closes, I: Serialize> Server<I> for Remote<T> {
    fn send(&mut self, inputs: Vec<I>, tick: Option<u64>) -> Option<u64> {
        let now = self.now();
        self.send_for(&inputs, tick, now)
    }

    fn hold(&mut self, inputs: Vec<I>, tick: u64) -> Option<u64> {
        let now = self.now();
        self.hold_at(&inputs, tick, now)
    }

    fn newest(&mut self) -> Option<Vec<u8>> {
        let now = self.now();
        self.newest_at(now)
    }

    fn over(&self) -> Option<String> {
        self.over.clone()
    }

    fn watches(&self) -> bool {
        self.watches
    }

    fn ahead(&mut self) -> Option<u64> {
        let now = self.now();
        self.ahead_at(now)
    }

    fn seat(&self) -> Option<(u32, String)> {
        self.seat.clone()
    }
}

/// The 32 bytes of a SHA-256 written in hex, as `kepler serve-game` prints it. Colons between the
/// bytes may stay.
///
/// # Errors
/// If it isn't one.
pub fn certificate_hash(text: &str) -> Result<[u8; 32], String> {
    let digits: String = text.chars().filter(|c| *c != ':').collect();
    let wrong = || format!("`{text}` isn't a SHA-256: it takes 64 hex digits");
    if digits.len() != 64 || !digits.is_ascii() {
        return Err(wrong());
    }
    let mut hash = [0; 32];
    for (byte, pair) in hash.iter_mut().zip(digits.as_bytes().chunks(2)) {
        let pair = std::str::from_utf8(pair).map_err(|_| wrong())?;
        *byte = u8::from_str_radix(pair, 16).map_err(|_| wrong())?;
    }
    Ok(hash)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::player::{Owner, Player};
    use crate::scene::{Pile, Scene, Throw};
    use kepler_math::Vec3;
    use kepler_netsim::{Chance, Channel, Impairments, Network, Received, SendError, Side};
    use kepler_replay::{Game, Header};
    use kepler_server::{Config, Host, Note};
    use kepler_wire::socket::{self, Listener};
    use std::{cell::RefCell, rc::Rc, time::Duration};

    /// A server played by the test.
    #[derive(Clone, Default)]
    struct Fake {
        states: Rc<RefCell<Vec<Vec<u8>>>>,
        sent: Rc<RefCell<Vec<Throw>>>,
        over: Rc<RefCell<Option<String>>>,
    }

    impl Server<Throw> for Fake {
        fn send(&mut self, inputs: Vec<Throw>, _: Option<u64>) -> Option<u64> {
            self.sent.borrow_mut().extend(inputs);
            None
        }

        fn newest(&mut self) -> Option<Vec<u8>> {
            self.states.borrow_mut().pop()
        }

        fn over(&self) -> Option<String> {
            self.over.borrow().clone()
        }
    }

    #[test]
    fn the_player_shows_the_snapshots_of_the_server() {
        const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 60 + 1);
        let fake = Fake::default();
        let mut player = Player::owned(
            Pile { bodies: 20 },
            Some(Owner::Server(Box::new(fake.clone()))),
        );
        player.advance(FRAME).unwrap();
        assert_eq!(player.status(), "waiting for the server");
        assert_eq!(player.ticks(), 0);

        // The server's run, 40 ticks ahead. Only its newest snapshot counts.
        let mut server = Scene::new(20);
        for tick in 0..40 {
            server.tick().unwrap();
            if tick > 35 {
                fake.states
                    .borrow_mut()
                    .insert(0, server.world().save().unwrap());
            }
        }
        player.advance(FRAME).unwrap();
        assert_eq!(
            player.ticks(),
            37,
            "the oldest that waited, as the fake gives them"
        );
        player.advance(FRAME).unwrap();
        player.advance(FRAME).unwrap();
        player.advance(FRAME).unwrap();
        assert_eq!(player.ticks(), 40);
        assert_eq!(player.hash().unwrap(), server.world().hash().unwrap());
        // Each snapshot that it restored, with its tick, for `kepler replay check --hashes`.
        assert!(player.has_server());
        let ticks: Vec<u64> = player.restored().iter().map(|(tick, _)| *tick).collect();
        assert_eq!(ticks, [37, 38, 39, 40]);
        assert_eq!(player.restored()[3].1, server.world().hash().unwrap());
        assert!(!player.picture().things.is_empty());
        assert_ne!(player.status(), "waiting for the server");

        // Nothing came, so nothing runs: the server owns the time. Nor does a pause or a step.
        player.advance(FRAME * 5).unwrap();
        player.pause_or_go_on();
        assert!(!player.is_paused());
        player.step().unwrap();
        assert_eq!(player.ticks(), 40);
        assert!(player.replay().is_err());

        // The person's throws go to the server, and a restart is the game's own, if it has one.
        player.input(vec![]);
        player.input(vec![ball()]);
        player.restart();
        assert_eq!(fake.sent.borrow().len(), 1);

        // Once it ended, it says why, and the keys go nowhere.
        *fake.over.borrow_mut() = Some("the server went away".into());
        player.input(vec![ball()]);
        assert_eq!(fake.sent.borrow().len(), 1);
        assert!(
            player.status().ends_with(" | the server went away"),
            "{}",
            player.status()
        );
    }

    /// A server played by the test, to a player that drives: it says how far the player may run.
    #[derive(Clone, Default)]
    struct Driven {
        states: Rc<RefCell<Vec<Vec<u8>>>>,
        ahead: Rc<RefCell<Option<u64>>>,
    }

    impl Server<Throw> for Driven {
        fn send(&mut self, _: Vec<Throw>, tick: Option<u64>) -> Option<u64> {
            let ahead = (*self.ahead.borrow())?;
            Some(tick.unwrap_or(0).max(ahead))
        }

        fn newest(&mut self) -> Option<Vec<u8>> {
            self.states.borrow_mut().pop()
        }

        fn ahead(&mut self) -> Option<u64> {
            *self.ahead.borrow()
        }
        fn over(&self) -> Option<String> {
            None
        }
    }

    /// A player that drives and its server at tick 37, with a snapshot of tick 30.
    fn driving() -> (Player<Pile>, Driven, Scene) {
        let fake = Driven::default();
        let mut player = Player::owned(
            Pile { bodies: 20 },
            Some(Owner::Server(Box::new(fake.clone()))),
        );
        let mut server = Scene::new(20);
        for _ in 0..30 {
            server.tick().unwrap();
        }
        fake.states
            .borrow_mut()
            .push(server.world().save().unwrap());
        *fake.ahead.borrow_mut() = Some(40);
        player.advance(Duration::from_millis(16)).unwrap();
        (player, fake, server)
    }

    /// Inputs on every frame at 240 Hz, four a tick, while the server's clock stands still: the
    /// player runs at most one tick past where its inputs arrive in time, and not faster than the
    /// server (#861).
    #[test]
    fn frequent_inputs_dont_run_the_prediction_faster() {
        let (mut player, fake, _) = driving();
        assert_eq!(player.ticks(), 34, "at most 4 ticks a frame");
        for _ in 0..200 {
            player.input(vec![ball()]);
            player.advance(Duration::from_micros(4_167)).unwrap();
            assert!(player.ticks() <= 41, "ran to {}", player.ticks());
        }
        assert_eq!(player.ticks(), 41, "the inputs show");
        // Once the server's clock goes on, so does the player, a tick at a time.
        *fake.ahead.borrow_mut() = Some(41);
        player.input(vec![ball()]);
        player.advance(Duration::from_micros(4_167)).unwrap();
        assert_eq!(player.ticks(), 42);
    }

    /// The server says WATCH on a frame without a snapshot: the player shows the server's newest
    /// state at once, and not what it predicted of its own inputs (#861).
    #[test]
    fn a_player_that_watches_goes_back_to_the_servers_state() {
        let (mut player, fake, server) = driving();
        for _ in 0..4 {
            player.input(vec![ball()]);
            player.advance(Duration::from_millis(16)).unwrap();
        }
        assert_eq!(player.ticks(), 41);
        *fake.ahead.borrow_mut() = None;
        player.advance(Duration::from_millis(16)).unwrap();
        assert_eq!(player.ticks(), 30);
        assert_eq!(player.hash().unwrap(), server.world().hash().unwrap());
        // It stays there until the next snapshot.
        player.advance(Duration::from_millis(16)).unwrap();
        assert_eq!(player.ticks(), 30);
    }

    /// At 240 Hz, a second input in a tick that the player already ran shows on the next frame
    /// too: the player runs that tick again, as the server will (#861).
    #[test]
    fn a_second_input_in_a_tick_shows_on_the_next_frame() {
        const FRAME: Duration = Duration::from_micros(4_167);
        let (mut player, _, mut server) = driving();
        while player.ticks() < 40 {
            player.advance(FRAME).unwrap();
        }
        let shown = |player: &Player<Pile>| player.picture().things.len();
        let before = shown(&player);
        player.input(vec![ball()]);
        player.advance(FRAME).unwrap();
        assert_eq!((player.ticks(), shown(&player)), (41, before + 1));
        player.input(vec![ball()]);
        player.advance(FRAME).unwrap();
        assert_eq!(
            (player.ticks(), shown(&player)),
            (41, before + 2),
            "on the next frame"
        );
        // The server runs both in tick 40, and so did the player.
        for _ in 30..40 {
            server.tick().unwrap();
        }
        server.input(&ball()).unwrap();
        server.input(&ball()).unwrap();
        server.tick().unwrap();
        assert_eq!(player.hash().unwrap(), server.world().hash().unwrap());
    }

    /// The player predicts a throw that hits the pile, and the server refuses it. The pile is
    /// never predicted: it is shown where the server had it, on the way between two of its
    /// snapshots, so the throw never shows on it (#861).
    #[test]
    fn the_others_are_shown_where_the_server_had_them() {
        use crate::show::Show;
        const FRAME: Duration = Duration::from_millis(16);
        let (mut player, fake, mut server) = driving();
        let mut pile = Pile { bodies: 20 };
        let mut at = |scene: &Scene| -> Vec<Vec3> {
            let seen = pile.see(scene).into_iter();
            seen.map(|seen| seen.thing.at.position).collect()
        };
        let shown = |player: &Player<Pile>| -> Vec<Vec3> {
            let things = player.picture().things.into_iter();
            things.map(|thing| thing.at.position).collect()
        };
        let near = |shown: &[Vec3], want: &[Vec3], why: &str| {
            assert!(shown.len() >= want.len(), "{why}");
            for (i, (shown, want)) in shown.iter().zip(want).enumerate() {
                let off = (*shown - *want).length();
                assert!(off < 1e-4, "{why}: body {i} is {off} off");
            }
        };
        let at_30 = at(&server);
        // The first is the floor. Into tick 34, so that it hits the body before tick 40.
        *fake.ahead.borrow_mut() = Some(34);
        player.input(vec![Throw {
            from: at_30[1] + Vec3::Y * 2.0,
            velocity: Vec3::Y * -30.0,
        }]);
        *fake.ahead.borrow_mut() = Some(40);
        for _ in 0..2 {
            player.advance(FRAME).unwrap();
        }
        assert_eq!(player.ticks(), 40);
        near(&shown(&player), &at_30, "predicted 10 ticks and a hit");
        for _ in 30..35 {
            server.tick().unwrap();
        }
        let at_35 = at(&server);
        assert!((at_35[1] - at_30[1]).length() > 1e-3, "the pile moves");
        fake.states
            .borrow_mut()
            .push(server.world().save().unwrap());
        player.advance(FRAME).unwrap();
        assert_eq!(player.ticks(), 40);
        near(&shown(&player), &at_30, "the correction");
        // 16 ms is 0.96 of a tick, of the 5 between the two snapshots.
        player.advance(FRAME).unwrap();
        let part = 0.96 / 5.0;
        let way: Vec<Vec3> = at_30
            .iter()
            .zip(&at_35)
            .map(|(a, b)| *a + (*b - *a) * part)
            .collect();
        near(&shown(&player), &way, "on the way");
        for _ in 0..5 {
            player.advance(FRAME).unwrap();
        }
        near(&shown(&player), &at_35, "the newest");
    }

    /// The pile, with one ball as the own hero, which the camera follows.
    struct Hero {
        pile: Pile,
        hero: kepler_ecs::Entity,
    }

    impl crate::show::Show for Hero {
        type Game = Scene;

        fn start(&mut self) -> Scene {
            self.pile.start()
        }

        fn see(&mut self, scene: &Scene) -> Vec<crate::show::Seen> {
            let mut seen = self.pile.see(scene);
            for seen in &mut seen {
                seen.is_focus = seen.key.0 == self.hero;
            }
            seen
        }

        fn places(&self, scene: &Scene) -> std::collections::BTreeMap<kepler_ecs::Entity, Vec3> {
            self.pile.places(scene)
        }

        fn status(&self, scene: &Scene) -> String {
            self.pile.status(scene)
        }
    }

    /// The hero flies on while the server's snapshots differ only in another ball, which the player
    /// didn't predict. Each snapshot restores and runs again to the same hero, so the hero is shown
    /// where it is predicted: its own flight on the frame's new ticks is no correction (#861).
    #[test]
    fn a_correction_of_another_one_doesnt_hold_the_hero_back() {
        use crate::show::Show;
        const FRAME: Duration = Duration::from_millis(16);
        let mut server = Scene::new(20);
        let before = Pile { bodies: 20 }.places(&server);
        server
            .input(&Throw {
                from: Vec3::new(-30.0, 40.0, 0.0),
                velocity: Vec3::new(8.0, 15.0, 0.0),
            })
            .unwrap();
        server.tick().unwrap();
        let places = Pile { bodies: 20 }.places(&server);
        let hero = *places.keys().find(|e| !before.contains_key(e)).unwrap();
        for _ in 1..30 {
            server.tick().unwrap();
        }
        let fake = Driven::default();
        let show = Hero {
            pile: Pile { bodies: 20 },
            hero,
        };
        let mut player = Player::owned(show, Some(Owner::Server(Box::new(fake.clone()))));
        fake.states
            .borrow_mut()
            .push(server.world().save().unwrap());
        *fake.ahead.borrow_mut() = Some(40);
        for _ in 0..3 {
            player.advance(FRAME).unwrap();
        }
        assert_eq!(player.ticks(), 40);
        let hero_at = |scene: &Scene| Pile { bodies: 20 }.places(scene)[&hero];
        for round in 0..3_u64 {
            // Another ball that only the server has, far from the hero.
            server
                .input(&Throw {
                    from: Vec3::new(30.0, 40.0, 30.0 + round as f32 * 5.0),
                    velocity: Vec3::Y * 5.0,
                })
                .unwrap();
            for _ in 0..5 {
                server.tick().unwrap();
            }
            fake.states
                .borrow_mut()
                .push(server.world().save().unwrap());
            // The player runs 4 more ticks on the frame of the snapshot.
            let ahead = 44 + round * 4;
            *fake.ahead.borrow_mut() = Some(ahead);
            player.advance(FRAME).unwrap();
            assert_eq!(player.ticks(), ahead);
            // The server's own run to that tick is what the player predicts.
            let mut want = Scene::new(20);
            want.world_mut()
                .load(&server.world().save().unwrap())
                .unwrap();
            while want.world().tick() < ahead {
                want.tick().unwrap();
            }
            let shown = player.picture().focus.unwrap();
            let off = (shown - hero_at(&want)).length();
            assert!(off < 1e-4, "round {round}: the hero is shown {off} behind");
        }
    }

    /// A snapshot comes that is newer than the player's prediction, as after a stalled frame. The
    /// player runs nothing again, so the hero's place before and after belong to different ticks:
    /// the flight between them is no correction, and the hero is shown where the server has it.
    #[test]
    fn a_snapshot_ahead_of_the_prediction_doesnt_hold_the_hero_back() {
        use crate::show::Show;
        const FRAME: Duration = Duration::from_millis(16);
        let mut server = Scene::new(20);
        let before = Pile { bodies: 20 }.places(&server);
        server
            .input(&Throw {
                from: Vec3::new(-30.0, 40.0, 0.0),
                velocity: Vec3::new(8.0, 15.0, 0.0),
            })
            .unwrap();
        server.tick().unwrap();
        let places = Pile { bodies: 20 }.places(&server);
        let hero = *places.keys().find(|e| !before.contains_key(e)).unwrap();
        for _ in 1..30 {
            server.tick().unwrap();
        }
        let fake = Driven::default();
        let show = Hero {
            pile: Pile { bodies: 20 },
            hero,
        };
        let mut player = Player::owned(show, Some(Owner::Server(Box::new(fake.clone()))));
        fake.states
            .borrow_mut()
            .push(server.world().save().unwrap());
        *fake.ahead.borrow_mut() = Some(40);
        for _ in 0..3 {
            player.advance(FRAME).unwrap();
        }
        assert_eq!(player.ticks(), 40);
        // The server ran past the prediction.
        while server.world().tick() < 46 {
            server.tick().unwrap();
        }
        fake.states
            .borrow_mut()
            .push(server.world().save().unwrap());
        player.advance(FRAME).unwrap();
        assert_eq!(player.ticks(), 46);
        let hero_at = Pile { bodies: 20 }.places(&server)[&hero];
        let shown = player.picture().focus.unwrap();
        let off = (shown - hero_at).length();
        assert!(off < 1e-4, "the hero is shown {off} behind");
    }

    /// The server says WATCH with a snapshot on the same frame: the player shows that snapshot,
    /// and doesn't blend from what it predicted (#861).
    #[test]
    fn a_watch_with_a_snapshot_shows_the_snapshot() {
        let (mut player, fake, mut server) = driving();
        for _ in 0..4 {
            player.input(vec![ball()]);
            player.advance(Duration::from_millis(16)).unwrap();
        }
        server.tick().unwrap();
        let state = server.world().save().unwrap();
        *fake.ahead.borrow_mut() = None;
        fake.states.borrow_mut().push(state.clone());
        player.advance(Duration::from_millis(1)).unwrap();
        let watcher = Fake::default();
        watcher.states.borrow_mut().push(state);
        let mut want = Player::owned(Pile { bodies: 20 }, Some(Owner::Server(Box::new(watcher))));
        want.advance(Duration::from_millis(1)).unwrap();
        assert_eq!(player.ticks(), 31);
        assert_eq!(player.picture(), want.picture());
    }

    fn ball() -> Throw {
        Throw {
            from: Vec3::new(0.0, 3.0, 20.0),
            velocity: Vec3::Z * -25.0,
        }
    }

    #[test]
    fn a_hash_takes_64_hex_digits() {
        let text = "00ff".repeat(16);
        let hash = certificate_hash(&text).unwrap();
        assert_eq!(hash[..2], [0, 0xff]);
        let colons: Vec<String> = hash.iter().map(|b| format!("{b:02X}")).collect();
        assert_eq!(certificate_hash(&colons.join(":")), Ok(hash));
        let said = certificate_hash("abc").unwrap_err();
        assert_eq!(said, "`abc` isn't a SHA-256: it takes 64 hex digits");
        assert!(certificate_hash(&"zz".repeat(32)).is_err());
        assert!(certificate_hash(&"é".repeat(32)).is_err());
    }

    /// One end of a simulated network, which the test and the remote share.
    pub(crate) struct Sim(pub Rc<RefCell<Network>>, pub Side);

    impl Transport for Sim {
        fn max_datagram(&self) -> usize {
            self.0.borrow_mut().endpoint(self.1).max_datagram()
        }

        fn send(&mut self, channel: Channel, bytes: Vec<u8>) -> Result<(), SendError> {
            self.0.borrow_mut().endpoint(self.1).send(channel, bytes)
        }

        fn receive(&mut self) -> Option<Received> {
            self.0.borrow_mut().endpoint(self.1).receive()
        }
    }

    impl Closes for Sim {
        fn is_closed(&self) -> bool {
            false
        }
    }

    /// A server that stalls as a busy machine does: it rushes the ticks it missed up to half a
    /// second, and gives up more. In microseconds of the server's clock.
    struct Stalls {
        origin: u64,
        done: u64,
    }

    const TICK: u64 = 16_667;
    const SECOND: u64 = 1_000_000;

    impl Stalls {
        /// Whether a tick is due at `now`. If it is far too late, the missed ticks are given up.
        fn due(&mut self, now: u64) -> bool {
            let due = self.origin + TICK * (self.done + 1);
            if now < due {
                return false;
            }
            if now - due > SECOND / 2 {
                self.origin += now - due;
            }
            self.done += 1;
            true
        }

        /// Stalled at `now`: on joining, now and then for a few frames, and once for 1.5 s.
        fn stalled(now: u64) -> bool {
            let join = (2 * SECOND..2 * SECOND + 400_000).contains(&now);
            let often = now % (5 * SECOND) < 300_000 && now > 3 * SECOND;
            let long = (30 * SECOND..31 * SECOND + SECOND / 2).contains(&now);
            join || often || long
        }
    }

    /// A minute of a server whose tick runs in bursts, over a link with lag, jitter and loss, to
    /// a client whose clock runs 0.2 % slow. Every input of the client reaches its tick, or
    /// the next one, and not much earlier than needed.
    #[test]
    fn inputs_arrive_in_time_however_the_server_ticks() {
        let link = Impairments {
            delay: 25_000,
            jitter: 15_000,
            loss: Chance::percent(1),
            ..Impairments::NONE
        };
        let network = Rc::new(RefCell::new(Network::symmetric(698, link)));
        let mut theirs = Sim(network.clone(), Side::A);
        let header = Header {
            build: 0,
            content: 0,
            scripts: 0,
            seed: 0,
        };
        let mut host = Host::new(Scene::new(3), header, Config::DEFAULT).unwrap();
        let mut stalls = Stalls { origin: 0, done: 0 };
        let mut remote: Option<Remote<Sim>> = None;
        let player = host.connect();
        let joined_at = 2 * SECOND;
        let clock = |t: u64| (t - joined_at) - (t - joined_at) / 500;
        let (mut queued, mut late, mut leads) = (0, vec![], vec![]);
        let mut frame = 0_u64;
        for t in (0..60 * SECOND).step_by(1000) {
            network.borrow_mut().advance_to(t);
            if t == joined_at {
                remote = Some(Remote::join(Sim(network.clone(), Side::B)).unwrap());
            }
            if !Stalls::stalled(t) {
                while stalls.due(t) {
                    for note in host.receive(player, &mut theirs, t).unwrap() {
                        match note {
                            Note::Queued { tick, .. } => {
                                queued += 1;
                                leads.push(tick.saturating_sub(host.next()));
                            }
                            Note::Input { tick, refused } => late.push((tick, refused)),
                            _ => {}
                        }
                    }
                    assert!(host.tick(t).unwrap().is_empty());
                    if host.players().next().is_some() {
                        host.send(player, &mut theirs).unwrap();
                    }
                }
            }
            // The client's frames, and a throw now and then.
            let Some(remote) = &mut remote else { continue };
            if t % TICK < 1000 {
                frame += 1;
                remote.newest_at(clock(t));
                if frame.is_multiple_of(20) {
                    remote.send_at(&[ball()], clock(t));
                }
            }
        }
        assert!(late.is_empty(), "{} refused: {late:?}", late.len());
        assert!(queued > 150, "{queued} inputs");
        // Once the server ticks steadily again, an input goes no more than a few ticks ahead
        // of the round trip of 50 ms and its jitter.
        let steady = &leads[leads.len() - 5..];
        assert!(steady.iter().all(|lead| *lead <= 8), "{steady:?}");
    }

    /// A late snapshot widens the spread of the arrivals, so the lead drops once it leaves the
    /// window. A release sent just after that still goes no earlier than its press.
    #[test]
    fn an_input_never_goes_before_the_one_sent_before() {
        let network = Rc::new(RefCell::new(Network::symmetric(699, Impairments::NONE)));
        let mut theirs = Sim(network.clone(), Side::A);
        let header = Header {
            build: 0,
            content: 0,
            scripts: 0,
            seed: 0,
        };
        let mut host = Host::new(Scene::new(3), header, Config::DEFAULT).unwrap();
        let player = host.connect();
        let mut remote = Remote::join(Sim(network.clone(), Side::B)).unwrap();
        let late_at = 3 * SECOND;
        let press_at = late_at + WINDOW - 1000;
        let release_at = late_at + WINDOW + 2000;
        let (mut queued, mut due) = (vec![], 0);
        for t in (0..release_at + 20 * TICK).step_by(1000) {
            network.borrow_mut().advance_to(t);
            if t >= due {
                due += TICK;
                for note in host.receive(player, &mut theirs, t).unwrap() {
                    if let Note::Queued { tick, .. } = note {
                        queued.push(tick);
                    }
                }
                host.tick(t).unwrap();
                if host.players().next().is_some() {
                    host.send(player, &mut theirs).unwrap();
                }
            }
            remote.newest_at(t);
            if t == late_at {
                // A snapshot that came 10 ticks late.
                let newest = remote.client.newest().expect("snapshots came");
                remote.ticks.as_mut().unwrap().heard(newest - 10, t);
            }
            if t == press_at || t == release_at {
                remote.send_at(&[ball()], t);
            }
        }
        assert_eq!(queued.len(), 2, "{queued:?}");
        assert!(queued[1] >= queued[0], "the release went first: {queued:?}");
    }

    /// Held keys go to the tick they are for, though a press already went to a later one, and
    /// they don't hold back the next press or release.
    #[test]
    fn held_keys_go_to_their_own_tick() {
        let network = Rc::new(RefCell::new(Network::symmetric(701, Impairments::NONE)));
        let mut theirs = Sim(network.clone(), Side::A);
        let header = Header {
            build: 0,
            content: 0,
            scripts: 0,
            seed: 0,
        };
        let mut host = Host::new(Scene::new(3), header, Config::DEFAULT).unwrap();
        let player = host.connect();
        let mut remote = Remote::join(Sim(network.clone(), Side::B)).unwrap();
        assert_eq!(remote.hold_at(&[ball()], 5, 0), None, "not welcomed yet");
        let mut sent = None;
        let mut queued = vec![];
        let mut due = 0;
        for t in (0..SECOND).step_by(1000) {
            network.borrow_mut().advance_to(t);
            if t >= due {
                due += TICK;
                for note in host.receive(player, &mut theirs, t).unwrap() {
                    if let Note::Queued { tick, .. } = note {
                        queued.push(tick);
                    }
                }
                host.tick(t).unwrap();
                if host.players().next().is_some() {
                    host.send(player, &mut theirs).unwrap();
                }
            }
            remote.newest_at(t);
            if t == SECOND / 2 {
                let press = remote.send_at(&[ball()], t).expect("welcomed");
                let held = remote.hold_at(&[ball()], press + 20, t);
                let earlier = remote.hold_at(&[ball()], press + 10, t);
                let release = remote.send_at(&[ball()], t).unwrap();
                sent = Some((press, held, earlier, release));
            }
        }
        let (press, held, earlier, release) = sent.unwrap();
        assert_eq!((held, earlier), (Some(press + 20), Some(press + 10)));
        assert!(release < press + 10, "the held keys held the release back");
        assert_eq!(queued, [press, press + 20, press + 10, release]);
    }

    /// The player says that it waits for the driver while the server says it watches.
    #[test]
    fn a_remote_knows_whether_it_watches() {
        let network = Rc::new(RefCell::new(Network::symmetric(700, Impairments::NONE)));
        let mut theirs = Sim(network.clone(), Side::A);
        let header = Header {
            build: 0,
            content: 0,
            scripts: 0,
            seed: 0,
        };
        let mut host = Host::new(Scene::new(3), header, Config::DEFAULT).unwrap();
        let player = host.connect();
        let mut remote = Remote::join(Sim(network.clone(), Side::B)).unwrap();
        let mut said = vec![];
        for t in (0..SECOND).step_by(1000) {
            network.borrow_mut().advance_to(t);
            host.receive(player, &mut theirs, t).unwrap();
            if t == SECOND / 4 {
                host.send_reliable(player, &mut theirs, WATCH.to_vec())
                    .unwrap();
            }
            if t == SECOND / 2 {
                host.send_reliable(player, &mut theirs, DRIVE.to_vec())
                    .unwrap();
            }
            remote.newest_at(t);
            let watches = Server::<Throw>::watches(&remote);
            if said.last() != Some(&watches) {
                said.push(watches);
            }
        }
        assert_eq!(said, [false, true, false]);
    }

    /// The server of a project: the player asks it for a seat as a person once welcomed, watches
    /// until the answer, and then sends for the player and role that it gives.
    #[test]
    fn a_remote_takes_the_seat_that_the_server_gives() {
        let network = Rc::new(RefCell::new(Network::symmetric(700, Impairments::NONE)));
        let mut theirs = Sim(network.clone(), Side::A);
        let header = Header {
            build: 0,
            content: 0,
            scripts: 0,
            seed: 0,
        };
        let mut host = Host::new(Scene::new(3), header, Config::DEFAULT).unwrap();
        let player = host.connect();
        let mut remote = Remote::take_seat(Sim(network.clone(), Side::B)).unwrap();
        assert!(Server::<Throw>::watches(&remote), "no seat yet");
        let mut asked = vec![];
        let mut answered = false;
        for t in (0..SECOND).step_by(1000) {
            network.borrow_mut().advance_to(t);
            for note in host.receive(player, &mut theirs, t).unwrap() {
                if let Note::Reliable(bytes) = note {
                    asked.push(String::from_utf8(bytes).unwrap());
                }
            }
            if !asked.is_empty() && !answered {
                host.send_reliable(player, &mut theirs, b"seat 1 helper".to_vec())
                    .unwrap();
                answered = true;
            }
            remote.newest_at(t);
        }
        assert_eq!(asked, ["take person"], "it asks once");
        assert_eq!(Server::<Throw>::seat(&remote), Some((1, "helper".into())));
        assert!(!Server::<Throw>::watches(&remote));
    }

    /// Only a `seat` with a number and a role is one.
    #[test]
    fn a_seat_takes_a_number_and_a_role() {
        assert_eq!(seat_of(b"seat 0 pilot"), Some((0, "pilot".into())));
        assert_eq!(seat_of(b"seat x pilot"), None);
        assert_eq!(seat_of(b"seat 0"), None);
        assert_eq!(seat_of(b"watch"), None);
        assert_eq!(seat_of(&[0xff]), None);
    }

    /// The lines of `--trace` of 16 s of a run 150 ms away each way, as `kepler serve-game --lag
    /// 150`, with two inputs every half second. The server reads what comes until `deaf`.
    fn traced_lines(deaf: Time) -> Vec<String> {
        let lag = Impairments {
            delay: 150_000,
            ..Impairments::NONE
        };
        let network = Rc::new(RefCell::new(Network::symmetric(701, lag)));
        let mut theirs = Sim(network.clone(), Side::A);
        let header = Header {
            build: 0,
            content: 0,
            scripts: 0,
            seed: 0,
        };
        let mut host = Host::new(Scene::new(3), header, Config::DEFAULT).unwrap();
        let player = host.connect();
        let lines = Rc::new(RefCell::new(Vec::<String>::new()));
        let written = lines.clone();
        let mut remote = Remote::join(Sim(network.clone(), Side::B))
            .unwrap()
            .traced(move |line| written.borrow_mut().push(line.to_owned()));
        let (mut due, mut frame) = (0, 0_u64);
        for t in (0..16 * SECOND).step_by(1000) {
            network.borrow_mut().advance_to(t);
            if t >= due {
                due += TICK;
                if t < deaf {
                    host.receive(player, &mut theirs, t).unwrap();
                }
                host.tick(t).unwrap();
                if host.players().next().is_some() {
                    host.send(player, &mut theirs).unwrap();
                }
            }
            if t % TICK < 1000 {
                frame += 1;
                remote.newest_at(t);
                if frame.is_multiple_of(30) {
                    // Two at once, as when several held keys are let go: each counts.
                    remote.send_at(&[ball(), ball()], t);
                }
            }
        }
        lines.take()
    }

    /// With `--trace`, a line every 5 s says the delay from an input to the snapshot that shows it.
    #[test]
    fn a_traced_remote_says_the_delay_of_its_inputs() {
        let lines = traced_lines(Time::MAX);
        assert_eq!(lines.len(), 3, "{lines:?}");
        // The round trip, the lead and a tick: about 400 ms, as #856 measured.
        let last = &lines[2];
        let delay: u64 = last
            .split("input to snapshot ~")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            .and_then(|ms| ms.parse().ok())
            .unwrap_or_else(|| panic!("no delay in {last}"));
        assert!((300..500).contains(&delay), "{last}");
        assert!(last.starts_with("trace 15 s:"), "{last}");
        // 10 sends of 2 inputs in 5 s, and the last one on its way.
        assert!(last.contains(", 20 inputs),"), "{last}");
        assert!(last.ends_with(" ~2 waiting"), "{last}");
        assert!(last.contains(" frame 16.7 ms"), "{last}");
        assert!(last.contains(" lead "), "{last}");
    }

    /// Snapshots of later ticks keep coming, but the server never had the inputs: none ran.
    #[test]
    fn a_trace_shows_no_input_that_the_server_never_had() {
        // The welcome has come by then, the first input not yet.
        let lines = traced_lines(SECOND * 4 / 10);
        assert_eq!(lines.len(), 3, "{lines:?}");
        for line in &lines {
            assert!(line.contains(" no input shown,"), "{line}");
        }
        assert!(lines[2].ends_with(" ~60 waiting"), "{lines:?}");
    }

    /// A host of a pile on a free port of localhost, which the test ticks by hand.
    #[test]
    fn a_remote_follows_a_server_on_localhost() {
        let mut listener = Listener::bind(([127, 0, 0, 1], 0).into()).unwrap();
        let url = format!(
            "https://127.0.0.1:{}",
            listener.local_addr().unwrap().port()
        );
        let connection = socket::connect(&url, listener.certificate_hash()).unwrap();
        let mut remote = Remote::join(connection).unwrap();
        let mut theirs = listener.wait_accept(Duration::from_secs(10)).unwrap();
        let header = Header {
            build: 0,
            content: 0,
            scripts: 0,
            seed: 0,
        };
        let mut host = Host::new(Scene::new(5), header, Config::DEFAULT).unwrap();
        let player = host.connect();
        let wait = Duration::from_secs(10);
        assert!(theirs.wait(wait), "no hello");
        let notes = host.receive(player, &mut theirs, 0).unwrap();
        assert_eq!(notes, [Note::Joined]);

        // Before the welcome, nothing goes and nothing comes.
        let throw = ball();
        Server::<Throw>::send(&mut remote, vec![throw], None);
        assert!(Server::<Throw>::newest(&mut remote).is_none());

        let mut world = Scene::new(5);
        let mut thrown = false;
        for tick in 1..=200 {
            host.tick(tick * 16_667).unwrap();
            host.send(player, &mut theirs).unwrap();
            assert!(remote.connection().wait(wait), "no snapshot");
            if let Some(state) = Server::<Throw>::newest(&mut remote) {
                world.world_mut().load(&state).unwrap();
                if !thrown && remote.client.welcome().is_some() {
                    Server::<Throw>::send(&mut remote, vec![throw], None);
                    thrown = true;
                }
            }
            theirs.wait(Duration::from_millis(1));
            host.receive(player, &mut theirs, tick * 16_667).unwrap();
            if world.world().tick() >= 100 && host.game().world().tick() > 100 && thrown {
                break;
            }
        }
        let (replay, _) = host.finish().unwrap();
        assert_eq!(replay.inputs.len(), 1, "the throw reached the server");
        assert!(world.world().tick() >= 100);
        assert_eq!(Server::<Throw>::over(&remote), None);

        // The server goes away.
        drop(theirs);
        drop(listener);
        let end = Instant::now() + Duration::from_secs(20);
        while Server::<Throw>::over(&remote).is_none() {
            assert!(Instant::now() < end, "the end went unseen");
            remote.connection().wait(Duration::from_millis(50));
            Server::<Throw>::newest(&mut remote);
        }
        assert_eq!(
            Server::<Throw>::over(&remote).unwrap(),
            "the server went away"
        );
    }
    /// Ten minutes of ticks over 150 ms each way, as `kepler serve-game --lag 150`, with a driver
    /// that throws now and then and a watcher that stops reading for two minutes, as a browser tab
    /// in the background does. The delay from each input to the tick that runs it, and to the
    /// snapshot that shows it, stays as it was at the start (#855).
    #[test]
    fn the_delay_of_an_input_stays_flat_over_ten_minutes_of_lag() {
        let link = Impairments {
            delay: 150_000,
            ..Impairments::NONE
        };
        let drives = Rc::new(RefCell::new(Network::symmetric(855, link)));
        let watches = Rc::new(RefCell::new(Network::symmetric(856, link)));
        let mut to_driver = Sim(drives.clone(), Side::A);
        let mut to_watcher = Sim(watches.clone(), Side::A);
        let header = Header {
            build: 0,
            content: 0,
            scripts: 0,
            seed: 0,
        };
        let mut host = Host::new(Scene::new(0), header, Config::DEFAULT).unwrap();
        let driver = host.connect();
        let watcher = host.connect();
        let mut remote = Remote::join(Sim(drives.clone(), Side::B)).unwrap();
        let mut other = Remote::join(Sim(watches.clone(), Side::B)).unwrap();
        let away = 4 * 60 * SECOND..6 * 60 * SECOND;
        // Each input: when it was sent, and once known, the tick that runs it, when that ran, and
        // when the snapshot after it arrived.
        let mut sent: Vec<u64> = vec![];
        let mut at: Vec<u64> = vec![];
        let mut ran: Vec<u64> = vec![];
        let mut shown: Vec<u64> = vec![];
        let (mut due, mut frame, mut end) = (0, 0_u64, 0);
        for t in (0..600 * SECOND).step_by(4000) {
            end = t;
            drives.borrow_mut().advance_to(t);
            watches.borrow_mut().advance_to(t);
            if t >= due {
                due += TICK;
                for note in host.receive(driver, &mut to_driver, t).unwrap() {
                    match note {
                        Note::Queued { at: tick, .. } => at.push(tick),
                        Note::Input { tick, refused } => panic!("{tick}: {refused}"),
                        _ => {}
                    }
                }
                host.receive(watcher, &mut to_watcher, t).unwrap();
                if at.len() > ran.len() && at[ran.len()] == host.next() {
                    ran.push(t);
                }
                host.tick(t).unwrap();
                for (player, link) in [(driver, &mut to_driver), (watcher, &mut to_watcher)] {
                    if host.players().any(|p| p == player) {
                        host.send(player, link).unwrap();
                    }
                }
            }
            if t % TICK < 4000 {
                frame += 1;
                remote.newest_at(t);
                if !away.contains(&t) {
                    other.newest_at(t);
                }
                let newest = remote.client.newest().unwrap_or(0);
                if shown.len() < ran.len() && newest > at[shown.len()] {
                    shown.push(t);
                }
                // One input at a time, so that each is measured alone.
                if frame.is_multiple_of(30) && sent.len() == shown.len() {
                    remote.send_at(&[ball()], t);
                    if remote.client.pending() > 0 {
                        sent.push(t);
                    }
                }
            }
        }
        let n = shown.len();
        assert!(n > 1000, "{n} inputs went the whole way");
        let delays = |until: &[u64], range: std::ops::Range<usize>| {
            let total: u64 = range.clone().map(|i| until[i] - sent[i]).sum();
            total / (range.len() as u64) / 1000
        };
        let (run_first, run_last) = (delays(&ran, 0..100), delays(&ran, n - 100..n));
        let (shown_first, shown_last) = (delays(&shown, 0..100), delays(&shown, n - 100..n));
        // Three ticks of 16.7 ms: rounding and the phase of the frames against the ticks.
        assert!(
            run_last <= run_first + 50 && shown_last <= shown_first + 50,
            "to the tick that runs it: {run_first} ms at first, {run_last} ms at the end; to the \
             snapshot that shows it: {shown_first} ms at first, {shown_last} ms at the end"
        );
        // The way there and back, and a few ticks: nothing waits that shouldn't. A mean hides a
        // spike, so each input must keep to it too, also the one still on its way at the end.
        const LIMIT: u64 = (300 + 150) * 1000;
        assert!(shown_last < LIMIT / 1000, "{shown_last} ms");
        for i in 0..n {
            let delay = shown[i] - sent[i];
            assert!(
                delay < LIMIT,
                "input {i}, sent at {} us, took {delay} us",
                sent[i]
            );
        }
        if let Some(&last) = sent.get(n) {
            assert!(
                end - last < LIMIT,
                "input {n}, sent at {last} us, is not shown by {end} us"
            );
        }
        // Inputs keep going the whole way: a stall near the end would leave the means above
        // describing only the time before it.
        assert!(
            end - shown[n - 1] < 2 * SECOND,
            "the last input was shown at {} us, the run ended at {end} us",
            shown[n - 1]
        );
        assert!(host.players().count() == 2, "the watcher stayed");
    }

    /// Four minutes of arena over 150 ms each way, as `kepler serve-game --lag 150`, with a
    /// driver that walks and starts a new round once a minute, as Enter does after a victory or a
    /// defeat. A restart makes a new world, but its tick goes on, so nothing that counts ticks
    /// starts again: the delay from an input to the snapshot that shows it, after the third
    /// restart, is the one before the first (#855).
    #[test]
    fn the_delay_of_an_input_stays_the_same_after_three_restarts() {
        use kepler_arena::{Arena, DOCUMENTS, Input, Setup};
        use std::sync::Arc;

        let link = Impairments {
            delay: 150_000,
            ..Impairments::NONE
        };
        let network = Rc::new(RefCell::new(Network::symmetric(857, link)));
        let mut theirs = Sim(network.clone(), Side::A);
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let header = setup.header(7);
        let mut host = Host::new(Arena::new(&setup, 7), header, Config::DEFAULT).unwrap();
        let hero = |arena: &Arena| arena.actors().find(|a| a.is_player)?.position;
        let spawn = hero(host.game()).unwrap();
        let from_spawn = |arena: &Arena| (hero(arena).unwrap() - spawn).length();
        let driver = host.connect();
        let mut remote = Remote::join(Sim(network.clone(), Side::B)).unwrap();
        // Each input: whether it restarts, when it was sent, the tick that runs it, and when the
        // snapshot after that tick arrived.
        let mut restarts: Vec<bool> = vec![];
        let mut sent: Vec<u64> = vec![];
        let mut at: Vec<u64> = vec![];
        let mut shown: Vec<u64> = vec![];
        let (mut due, mut frame, mut way) = (0, 0_u64, 1.0);
        let mut moved = false;
        for t in (0..240 * SECOND).step_by(4000) {
            network.borrow_mut().advance_to(t);
            if t >= due {
                due += TICK;
                for note in host.receive(driver, &mut theirs, t).unwrap() {
                    match note {
                        Note::Queued { tick, at: runs } => {
                            assert_eq!(runs, tick, "an input came late");
                            at.push(runs);
                        }
                        Note::Input { tick, refused } => panic!("{tick}: {refused}"),
                        _ => {}
                    }
                }
                let restarts_now = at
                    .iter()
                    .zip(&restarts)
                    .any(|(tick, restarts)| *restarts && *tick == host.next());
                let refused = host.tick(t).unwrap();
                assert!(refused.is_empty(), "{refused:?}");
                if restarts_now {
                    assert!(moved, "the hero walked before the restart");
                    let off = from_spawn(host.game());
                    assert!(
                        off < 0.1,
                        "a new round starts at the spawn, not {off} m off"
                    );
                    moved = false;
                }
                moved |= from_spawn(host.game()) > 1.0;
                if host.players().next().is_some() {
                    host.send(driver, &mut theirs).unwrap();
                }
            }
            if t % TICK < 4000 {
                frame += 1;
                remote.newest_at(t);
                let newest = remote.client.newest().unwrap_or(0);
                if shown.len() < at.len() && newest > at[shown.len()] {
                    shown.push(t);
                }
                // Enough once 50 inputs follow the third restart: no fourth one, and the time
                // that is left lets the last input arrive.
                let enough = restarts.iter().filter(|r| **r).count() == 3
                    && restarts.iter().rev().take_while(|r| !**r).count() >= 50;
                // One input at a time, so that each is measured alone.
                if frame.is_multiple_of(30) && sent.len() == shown.len() && !enough {
                    let restart = frame.is_multiple_of(60 * 60);
                    let input = if restart {
                        Input::Restart
                    } else {
                        way = -way;
                        Input::Move([way, 1.0])
                    };
                    remote.send_at(&[input], t);
                    if remote.client.pending() > 0 {
                        sent.push(t);
                        restarts.push(restart);
                    }
                }
            }
        }
        // A lost input stops the sending, so the delays below would leave it out.
        assert_eq!(shown.len(), sent.len(), "an input was never shown");
        let n = shown.len();
        let restarted: Vec<usize> = (0..n).filter(|i| restarts[*i]).collect();
        assert_eq!(restarted.len(), 3, "three restarts went the whole way");
        let delay = |range: std::ops::Range<usize>| {
            let total: u64 = range.clone().map(|i| shown[i] - sent[i]).sum();
            total / (range.len() as u64) / 1000
        };
        let before = delay(restarted[0] - 50..restarted[0]);
        let after = delay(restarted[2] + 1..restarted[2] + 51);
        // A tick of 16.7 ms: the phase of the frames against the ticks.
        assert!(
            after.abs_diff(before) <= 17,
            "{before} ms before the first restart, {after} ms after the third"
        );
        // The way there and back, and a few ticks.
        for i in 0..n {
            let delay = shown[i] - sent[i];
            assert!(
                delay < 450_000,
                "input {i}, sent at {} us, took {delay} us",
                sent[i]
            );
        }
    }
}
