//! Simulated lag and loss for `kepler serve-game --lag --loss`: a `kepler-netsim` network sits
//! between the host and each real connection. The host's end is side A, the socket's is side B.
//! What the host sends crosses the network before it reaches the socket, and what the socket
//! receives crosses it before it reaches the host. Time is in microseconds of the server's clock.

use kepler_netsim::{Chance, Channel, Impairments, Network, Received, SendError, Side, Transport};

/// Bigger than any datagram or message the socket takes, so that the network refuses none: the
/// socket's own limits still hold, and each message is one packet that is lost or not.
const PACKET: usize = 1 << 24;

/// How a link is impaired, each way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lag {
    /// Milliseconds that each packet takes, each way.
    pub millis: u32,
    /// The percent of datagrams lost, each way. A lost packet of a message is sent again.
    pub loss: u32,
}

impl Lag {
    pub fn is_none(self) -> bool {
        self == Lag::default()
    }

    fn impairments(self) -> Impairments {
        Impairments {
            delay: u64::from(self.millis) * 1000,
            loss: Chance::percent(self.loss),
            mtu: PACKET,
            ..Impairments::NONE
        }
    }
}

/// The server's clock, in microseconds.
pub type Clock = Box<dyn Fn() -> u64>;

/// A transport that reaches `inner` through a simulated network. [`Lagged::pump`] moves what is
/// due between the two: call it before receiving and after sending.
pub struct Lagged<T> {
    inner: T,
    network: Option<Network>,
    clock: Clock,
}

impl<T: Transport> Lagged<T> {
    /// No network at all without lag or loss, so that nothing changes then. Each send, and each
    /// message the socket hands over in [`Lagged::pump`], reads `clock`: the network would
    /// otherwise date it earlier, and cut the lag short by the time since, such as a slow tick.
    pub fn new(inner: T, lag: Lag, seed: u64, clock: Clock) -> Self {
        let network = (!lag.is_none()).then(|| Network::symmetric(seed, lag.impairments()));
        Lagged {
            inner,
            network,
            clock,
        }
    }

    pub fn inner(&self) -> &T {
        &self.inner
    }

    /// Moves the network to `now`: hands the socket what reached it, and the network what the
    /// socket received. A clock that went back counts as now.
    pub fn pump(&mut self, now: u64) {
        let Some(network) = &mut self.network else {
            return;
        };
        network.advance_to(now.max(network.now()));
        let mut far = network.endpoint(Side::B);
        while let Some(Received { channel, bytes }) = far.receive() {
            // The socket takes a datagram this big when it was sent, and its limit only grows.
            // A closed socket drops it, as a lost one.
            let _ = self.inner.send(channel, bytes);
        }
        while let Some(Received { channel, bytes }) = self.inner.receive() {
            // Dated by the clock, not `now`: the server may have paused since it read `now`, and
            // the message would then skip that part of the lag.
            network.advance_to((self.clock)().max(network.now()));
            network
                .endpoint(Side::B)
                .send(channel, bytes)
                .expect("the network takes what the socket took");
        }
    }

    /// When the next packet reaches the socket, on the server's clock.
    pub fn next_out(&self) -> Option<u64> {
        self.network.as_ref()?.next_arrival(Side::B)
    }
}

impl<T: Transport> Transport for Lagged<T> {
    fn max_datagram(&self) -> usize {
        self.inner.max_datagram()
    }

    fn send(&mut self, channel: Channel, bytes: Vec<u8>) -> Result<(), SendError> {
        let Some(network) = &mut self.network else {
            return self.inner.send(channel, bytes);
        };
        let max = self.inner.max_datagram();
        if channel == Channel::Datagram && bytes.len() > max {
            return Err(SendError::TooLarge {
                len: bytes.len(),
                max,
            });
        }
        network.advance_to((self.clock)().max(network.now()));
        network.endpoint(Side::A).send(channel, bytes)
    }

    fn receive(&mut self) -> Option<Received> {
        match &mut self.network {
            Some(network) => network.endpoint(Side::A).receive(),
            None => self.inner.receive(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::*;

    /// The socket's end, with the far side of a perfect network behind it.
    struct Socket {
        network: Network,
    }

    impl Socket {
        fn new() -> Self {
            Socket {
                network: Network::symmetric(1, Impairments::NONE),
            }
        }
    }

    impl Transport for Socket {
        fn max_datagram(&self) -> usize {
            1200
        }

        fn send(&mut self, channel: Channel, bytes: Vec<u8>) -> Result<(), SendError> {
            self.network.endpoint(Side::A).send(channel, bytes)
        }

        fn receive(&mut self) -> Option<Received> {
            self.network.endpoint(Side::A).receive()
        }
    }

    fn arrived(socket: &mut Socket) -> Vec<Vec<u8>> {
        let far = &mut socket.network;
        std::iter::from_fn(|| far.endpoint(Side::B).receive().map(|r| r.bytes)).collect()
    }

    /// A clock that stays at 0: only `pump` moves the network.
    fn still() -> Clock {
        Box::new(|| 0)
    }

    fn datagram(bytes: &[u8]) -> (Channel, Vec<u8>) {
        (Channel::Datagram, bytes.to_vec())
    }

    #[test]
    fn what_the_host_sends_and_receives_takes_the_lag() {
        let lag = Lag {
            millis: 150,
            loss: 0,
        };
        let mut lagged = Lagged::new(Socket::new(), lag, 7, still());
        let (channel, bytes) = datagram(b"snapshot");
        lagged.send(channel, bytes).unwrap();
        lagged.pump(149_999);
        assert!(arrived(&mut lagged.inner).is_empty(), "too soon");
        assert_eq!(lagged.next_out(), Some(150_000));
        lagged.pump(150_000);
        assert_eq!(arrived(&mut lagged.inner), [b"snapshot".to_vec()]);
        assert_eq!(lagged.next_out(), None);

        let far = &mut lagged.inner.network;
        far.endpoint(Side::B)
            .send(Channel::Message, b"input".to_vec())
            .unwrap();
        lagged.pump(160_000);
        assert_eq!(lagged.receive(), None, "too soon");
        lagged.pump(309_999);
        assert_eq!(lagged.receive(), None, "too soon");
        lagged.pump(310_000);
        let received = lagged.receive().unwrap();
        assert_eq!(received.bytes, b"input");
        // A clock that went back changes nothing.
        lagged.pump(5);
        assert_eq!(lagged.receive(), None);
    }

    #[test]
    fn a_send_long_after_the_last_pump_still_takes_the_whole_lag() {
        let lag = Lag {
            millis: 150,
            loss: 0,
        };
        let time = Rc::new(Cell::new(0));
        let clock = Rc::clone(&time);
        let mut lagged = Lagged::new(Socket::new(), lag, 7, Box::new(move || clock.get()));
        lagged.pump(0);
        // A slow tick: the server sends 40 ms after it last pumped.
        time.set(40_000);
        lagged.send(Channel::Message, b"welcome".to_vec()).unwrap();
        lagged.send_latest(b"snapshot".to_vec()).unwrap();
        assert_eq!(lagged.next_out(), Some(190_000));
        lagged.pump(189_999);
        assert!(arrived(&mut lagged.inner).is_empty(), "too soon");
        lagged.pump(190_000);
        assert_eq!(
            arrived(&mut lagged.inner),
            [b"welcome".to_vec(), b"snapshot".to_vec()]
        );
    }

    #[test]
    fn what_the_socket_receives_after_a_stale_pump_still_takes_the_whole_lag() {
        let lag = Lag {
            millis: 150,
            loss: 0,
        };
        let time = Rc::new(Cell::new(0));
        let clock = Rc::clone(&time);
        let mut lagged = Lagged::new(Socket::new(), lag, 7, Box::new(move || clock.get()));
        let far = &mut lagged.inner.network;
        far.endpoint(Side::B)
            .send(Channel::Message, b"hello".to_vec())
            .unwrap();
        // The server read 0 as now, then paused 40 ms before the socket handed it the hello.
        time.set(40_000);
        lagged.pump(0);
        lagged.pump(189_999);
        assert_eq!(lagged.receive(), None, "too soon");
        lagged.pump(190_000);
        assert_eq!(lagged.receive().unwrap().bytes, b"hello");
    }

    #[test]
    fn loss_drops_datagrams_and_delays_messages() {
        let lag = Lag {
            millis: 10,
            loss: 100,
        };
        let mut lagged = Lagged::new(Socket::new(), lag, 7, still());
        for _ in 0..50 {
            let (channel, bytes) = datagram(b"snapshot");
            lagged.send(channel, bytes).unwrap();
        }
        lagged.pump(1_000_000);
        assert!(
            arrived(&mut lagged.inner).is_empty(),
            "every datagram is lost"
        );

        let half = Lag {
            millis: 10,
            loss: 50,
        };
        let mut lagged = Lagged::new(Socket::new(), half, 7, still());
        for _ in 0..200 {
            let (channel, bytes) = datagram(b"snapshot");
            lagged.send(channel, bytes).unwrap();
        }
        lagged.pump(1_000_000);
        let came = arrived(&mut lagged.inner).len();
        assert!((50..150).contains(&came), "{came} of 200 came");
    }

    #[test]
    fn without_lag_it_passes_through_and_keeps_the_sockets_limit() {
        let mut lagged = Lagged::new(Socket::new(), Lag::default(), 7, still());
        let (channel, bytes) = datagram(b"now");
        lagged.send(channel, bytes).unwrap();
        assert_eq!(arrived(&mut lagged.inner), [b"now".to_vec()]);
        assert_eq!(lagged.next_out(), None);

        let lag = Lag { millis: 1, loss: 0 };
        let mut lagged = Lagged::new(Socket::new(), lag, 7, still());
        let said = lagged.send(Channel::Datagram, vec![0; 1201]).unwrap_err();
        assert_eq!(
            said,
            SendError::TooLarge {
                len: 1201,
                max: 1200
            }
        );
        assert_eq!(lagged.max_datagram(), 1200);
    }
}
