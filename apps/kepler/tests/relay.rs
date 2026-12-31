//! `kepler relay serve` on a free port of localhost, with two peers over real sockets that reach
//! only the relay. No test here opens an address outside this machine.
#![cfg(unix)]

use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use kepler_relay::{ALL, Channel, Peer, PeerId, Received, Status};
use kepler_wire::{
    Transport,
    socket::{self, Connection},
};

const WAIT: Duration = Duration::from_secs(30);

/// The relay, and the lines it prints.
struct Relay {
    child: Child,
    lines: mpsc::Receiver<String>,
}

impl Relay {
    fn start(port: &str) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_kepler"))
            .args(["relay", "serve", "--port", port])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (to, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in stdout.lines() {
                if to.send(line.unwrap()).is_err() {
                    return;
                }
            }
        });
        Relay { child, lines }
    }

    fn line_with(&self, part: &str) -> String {
        loop {
            let line = self.lines.recv_timeout(WAIT).unwrap();
            if line.contains(part) {
                return line;
            }
        }
    }

    /// The URL and the certificate's hash that it printed.
    fn address(&self) -> (String, [u8; 32]) {
        let line = self.line_with("runs on ");
        let url = line
            .split("runs on ")
            .nth(1)
            .unwrap()
            .split(',')
            .next()
            .unwrap()
            .to_owned();
        let line = self.line_with("SHA-256 is ");
        let hex = line.rsplit(' ').next().unwrap();
        let mut hash = [0; 32];
        for (i, byte) in hash.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
        }
        (url, hash)
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn join(url: &str, hash: [u8; 32], room: u64, me: PeerId) -> Peer<Connection> {
    let connection = socket::connect(url, hash).unwrap();
    let mut peer = Peer::join(connection, room, me, Connection::unsent).unwrap();
    let end = Instant::now() + WAIT;
    while peer.status() == Status::Joining {
        assert!(Instant::now() < end, "no answer from the relay");
        wait(&mut peer);
        assert_eq!(peer.receive_from(), None);
    }
    assert_eq!(peer.status(), Status::Joined);
    peer
}

/// Until something arrives, or a while.
fn wait(peer: &mut Peer<Connection>) {
    peer.get_mut().wait(Duration::from_millis(100));
}

/// What `peer` receives, until `count` came.
fn receive(peer: &mut Peer<Connection>, count: usize) -> Vec<(PeerId, Received)> {
    let mut got = vec![];
    let end = Instant::now() + WAIT;
    while got.len() < count {
        assert!(Instant::now() < end, "only {got:?} came through the relay");
        wait(peer);
        got.extend(std::iter::from_fn(|| peer.receive_from()));
    }
    got
}

#[test]
fn two_peers_that_reach_only_the_relay_talk_through_it() {
    let mut relay = Relay::start("0");
    let (url, hash) = relay.address();
    let mut a = join(&url, hash, 42, 1);
    let mut b = join(&url, hash, 42, 2);

    // Reliable messages, in both directions, one of them ordered after the other.
    a.send_to(2, Channel::Ordered, b"first".to_vec()).unwrap();
    a.send_to(ALL, Channel::Ordered, b"second".to_vec())
        .unwrap();
    b.send_to(1, Channel::Message, vec![7; 20_000]).unwrap();
    let to_b = receive(&mut b, 2);
    let bytes = |got: &[(PeerId, Received)]| -> Vec<(PeerId, Channel, Vec<u8>)> {
        got.iter()
            .map(|(from, r)| (*from, r.channel, r.bytes.clone()))
            .collect()
    };
    assert_eq!(
        bytes(&to_b),
        [
            (1, Channel::Ordered, b"first".to_vec()),
            (1, Channel::Ordered, b"second".to_vec()),
        ]
    );
    assert_eq!(
        bytes(&receive(&mut a, 1)),
        [(2, Channel::Message, vec![7; 20_000])]
    );

    // A snapshot larger than a client of the socket may send goes in pieces, and arrives whole.
    let snapshot: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    a.talk_to(2);
    a.send_latest(snapshot.clone()).unwrap();
    a.talk_to(ALL);
    assert_eq!(
        bytes(&receive(&mut b, 1)),
        [(1, Channel::Ordered, snapshot)]
    );

    // Datagrams stay datagrams. One may be lost, so each side sends until one comes.
    let payload: Vec<u8> = (0..=255).collect();
    datagram(&mut a, &mut b, 1, &payload);
    datagram(&mut b, &mut a, 2, &payload);
    assert!(a.max_datagram() < a.get_ref().max_datagram());

    // A signal stops it, and it says what it did.
    drop((a, b));
    let id = relay.child.id().to_string();
    assert!(
        Command::new("kill")
            .args(["-INT", &id])
            .status()
            .unwrap()
            .success()
    );
    let stopped = relay.line_with("the relay stopped");
    assert!(relay.child.wait().unwrap().success(), "{stopped}");
    assert!(
        stopped.contains(" forwarded, 0 dropped, 0 joins refused, 0 damaged, 0 let go"),
        "{stopped}"
    );
}

/// A game server that makes large snapshots faster than the relay takes them, through a peer made
/// as any other: only the newest waits, so its connection never owes much more than one.
#[test]
fn large_snapshots_faster_than_the_relay_takes_them_replace_each_other() {
    let relay = Relay::start("0");
    let (url, hash) = relay.address();
    let mut server = join(&url, hash, 42, 1);
    let mut client = join(&url, hash, 42, 2);
    let snapshot = |n: u8| vec![n; 300_000];
    // 18 MB, at a relay that sends 1 MiB a second for each peer.
    let mut most = 0;
    for n in 0..60 {
        server.send_latest(snapshot(n)).unwrap();
        most = most.max(server.get_ref().unsent());
    }
    let mut came = vec![];
    let end = Instant::now() + WAIT;
    while came.last() != Some(&59) {
        assert!(Instant::now() < end, "only {came:?} came through the relay");
        // A receive lets the snapshot that waits go once the last one went.
        assert_eq!(server.receive_from(), None);
        most = most.max(server.get_ref().unsent());
        wait(&mut client);
        while let Some((from, got)) = client.receive_from() {
            assert_eq!(
                (from, got.channel, got.bytes.len()),
                (1, Channel::Ordered, 300_000)
            );
            came.push(got.bytes[0]);
        }
    }
    assert!(most < 1 << 20, "the connection owed {most} bytes");
    assert!(came.len() < 10, "{came:?}");
    assert!(came.is_sorted(), "{came:?}");
}

#[test]
fn a_port_in_use_and_wrong_arguments_say_so() {
    let relay = Relay::start("0");
    let (url, _) = relay.address();
    let port = url.rsplit(':').next().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["relay", "serve", "--port", port])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let said = String::from_utf8(output.stderr).unwrap();
    assert!(
        said.starts_with(&format!("can't listen on 127.0.0.1:{port}: ")),
        "{said}"
    );

    let output = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["relay"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let said = String::from_utf8(output.stderr).unwrap();
    assert!(said.contains("Run `kepler relay serve --help`"), "{said}");

    let output = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(["relay", "serve", "--help"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .starts_with("usage: kepler relay serve")
    );
}

/// Sends `payload` as datagrams until one reaches `receiver`, from `from`.
fn datagram(
    sender: &mut Peer<Connection>,
    receiver: &mut Peer<Connection>,
    from: PeerId,
    payload: &[u8],
) {
    let end = Instant::now() + WAIT;
    let got = loop {
        assert!(Instant::now() < end, "no datagram came through the relay");
        sender
            .send_to(ALL, Channel::Datagram, payload.to_vec())
            .unwrap();
        wait(receiver);
        if let Some(got) = receiver.receive_from() {
            break got;
        }
    };
    assert_eq!(got.0, from);
    assert_eq!(got.1.channel, Channel::Datagram);
    assert_eq!(got.1.bytes, payload);
}
