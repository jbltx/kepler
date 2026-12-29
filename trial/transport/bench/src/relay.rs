//! A UDP relay between a client and a server: a fixed one-way delay and a seeded loss on each
//! direction. Constant delay keeps the order, so the relay never reorders.
use std::net::{SocketAddr, UdpSocket};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1)
    }
    pub fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Counts {
    pub up: u64,
    pub up_dropped: u64,
    pub down: u64,
    pub down_dropped: u64,
}

/// Returns the address a client sends to.
pub fn start(server: SocketAddr, delay: Duration, loss: f64, seed: u64) -> (SocketAddr, Arc<Mutex<Counts>>, SocketAddr) {
    let a = UdpSocket::bind(SocketAddr::new(server.ip(), 0)).unwrap();
    let b = UdpSocket::bind(SocketAddr::new(server.ip(), 0)).unwrap();
    let a_addr = a.local_addr().unwrap();
    let b_addr = b.local_addr().unwrap();
    let client: Arc<Mutex<Option<SocketAddr>>> = Arc::new(Mutex::new(None));
    let counts = Arc::new(Mutex::new(Counts::default()));

    // client -> server
    {
        let (a, b) = (a.try_clone().unwrap(), b.try_clone().unwrap());
        let client = client.clone();
        let counts = counts.clone();
        let (tx, rx) = mpsc::channel::<(Instant, Vec<u8>)>();
        std::thread::spawn(move || {
            let mut rng = Rng::new(seed);
            let mut buf = vec![0u8; 65536];
            loop {
                let (n, from) = a.recv_from(&mut buf).unwrap();
                *client.lock().unwrap() = Some(from);
                let drop = rng.unit() < loss;
                let mut c = counts.lock().unwrap();
                c.up += 1;
                if drop {
                    c.up_dropped += 1;
                    continue;
                }
                tx.send((Instant::now() + delay, buf[..n].to_vec())).unwrap();
            }
        });
        std::thread::spawn(move || {
            for (at, pkt) in rx {
                let now = Instant::now();
                if at > now {
                    std::thread::sleep(at - now);
                }
                let _ = b.send_to(&pkt, server);
            }
        });
    }
    // server -> client
    {
        let counts = counts.clone();
        let (tx, rx) = mpsc::channel::<(Instant, Vec<u8>)>();
        let b2 = b;
        std::thread::spawn(move || {
            let mut rng = Rng::new(seed ^ 0xABCDEF);
            let mut buf = vec![0u8; 65536];
            loop {
                let (n, _) = b2.recv_from(&mut buf).unwrap();
                let drop = rng.unit() < loss;
                let mut c = counts.lock().unwrap();
                c.down += 1;
                if drop {
                    c.down_dropped += 1;
                    continue;
                }
                tx.send((Instant::now() + delay, buf[..n].to_vec())).unwrap();
            }
        });
        std::thread::spawn(move || {
            for (at, pkt) in rx {
                let now = Instant::now();
                if at > now {
                    std::thread::sleep(at - now);
                }
                if let Some(c) = *client.lock().unwrap() {
                    let _ = a.send_to(&pkt, c);
                }
            }
        });
    }
    (a_addr, counts, b_addr)
}
