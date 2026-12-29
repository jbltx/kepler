//! A run that a server owns, such as `kepler serve-game`: the player joins it by its address and
//! the SHA-256 of its certificate, over the WebTransport of `kepler-wire`. It shows the server's
//! snapshots and sends the person's inputs. It runs no tick of its own, and predicts nothing yet.

use kepler_wire::{Client, ClientEvent, Time, Transport};
use serde::Serialize;
use web_time::Instant;

/// The way to a server.
pub trait Server<I> {
    /// To the server, for the tick it runs next.
    fn send(&mut self, inputs: Vec<I>);

    /// The state of the newest snapshot that came since the last call, if one did.
    fn newest(&mut self) -> Option<Vec<u8>>;

    /// Why the run can't be followed any more, once it can't.
    fn over(&self) -> Option<String>;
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

/// How many ticks ahead of the server's clock an input goes, so that it comes before its tick.
const LEAD: u64 = 2;

/// The client's side of `kepler-wire` over a real connection.
pub struct Remote<T> {
    client: Client,
    connection: T,
    start: Instant,
    over: Option<String>,
}

impl<T: Closes> Remote<T> {
    /// Says hello to the server on a connection that is open.
    ///
    /// # Errors
    /// If the connection refuses the hello.
    pub fn join(mut connection: T) -> crate::Result<Self> {
        let mut client = Client::new();
        client.join(&mut connection, 0)?;
        Ok(Remote {
            client,
            connection,
            start: Instant::now(),
            over: None,
        })
    }

    /// The connection, such as to wait on it.
    #[cfg(test)]
    pub fn connection(&mut self) -> &mut T {
        &mut self.connection
    }

    fn now(&self) -> Time {
        u64::try_from(self.start.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    fn end(&mut self, why: String) {
        self.over.get_or_insert(why);
    }
}

impl<T: Closes, I: Serialize> Server<I> for Remote<T> {
    fn send(&mut self, inputs: Vec<I>) {
        let now = self.now();
        let Some(clock) = self.client.clock() else {
            // Before the welcome, a key does nothing.
            return;
        };
        let tick = clock.server_tick(now) + LEAD;
        for input in &inputs {
            let bytes = serde_json::to_vec(input).expect("inputs are JSON");
            if let Err(e) = self.client.input(tick, bytes) {
                self.end(format!("can't send an input: {e}"));
                return;
            }
        }
        if let Err(e) = self.client.send(&mut self.connection, now) {
            self.end(format!("can't send to the server: {e}"));
        }
    }

    fn newest(&mut self) -> Option<Vec<u8>> {
        if self.over.is_some() {
            return None;
        }
        let now = self.now();
        let mut newest = None;
        for event in self.client.receive(&mut self.connection, now) {
            match event {
                ClientEvent::Snapshot(rebuilt) => {
                    let state = rebuilt.snapshot().to_vec();
                    if let Err(e) = self.client.keep(&mut self.connection, rebuilt) {
                        self.end(format!("can't answer the server: {e}"));
                    }
                    newest = Some(state);
                }
                ClientEvent::Refused(why) => self.end(format!("the server refused us: {why:?}")),
                ClientEvent::Welcome(_) | ClientEvent::Reliable(_) | ClientEvent::Dropped(_) => {}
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
        newest
    }

    fn over(&self) -> Option<String> {
        self.over.clone()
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
mod tests {
    use super::*;
    use crate::player::{Owner, Player};
    use crate::scene::{Pile, Scene, Throw};
    use kepler_math::Vec3;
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
        fn send(&mut self, inputs: Vec<Throw>) {
            self.sent.borrow_mut().extend(inputs);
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
        Server::<Throw>::send(&mut remote, vec![throw]);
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
                    Server::<Throw>::send(&mut remote, vec![throw]);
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
}
