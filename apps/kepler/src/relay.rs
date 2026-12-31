//! `kepler relay serve`: forwards packets between peers that can't reach each other, over the
//! WebTransport sockets of `kepler-wire`. `kepler-relay` does the forwarding and never reads
//! game state.

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

use kepler_relay::{Limits, Relay};
use kepler_wire::socket::{Connection, Listener};
use lexopt::{Arg, Parser, ValueExt};

use crate::{
    play::{DONE, FAILED, Failure, exit, wrong},
    serve::{hex, lan_address, stop_on_signal},
};

const USAGE: &str = "usage: kepler relay serve [--port <port>] [--lan] [--rooms <n>] [--peers <n>]
                          [--rate <bytes>] [--burst <bytes>]

Forwards packets between peers that can't reach each other, over WebTransport. A peer joins a room
by id and sends to one peer of it or to all. The relay reads only the room and the peer, never
what they send. It runs until it is stopped.

  --port <port>    the UDP port: 4434 if you don't say, 0 for any free one
  --lan            listens on the local network too. Without it, only this machine can reach it
  --rooms <n>      the most rooms at once: 1024 if you don't say
  --peers <n>      the most peers in a room: 16 if you don't say
  --rate <bytes>   how many bytes a second the relay sends for one peer, each copy counted:
                   1048576 if you don't say. A peer that sends more waits
  --burst <bytes>  how many bytes a peer may send at once before it waits: 262144 if you don't say";

const PORT: u16 = 4434;
/// How long the relay waits for a new connection before it forwards again.
const POLL: Duration = Duration::from_millis(1);

#[derive(Debug, PartialEq)]
struct Options {
    port: u16,
    lan: bool,
    limits: Limits,
}

pub fn run(mut args: Parser) -> ExitCode {
    let served = parse(&mut args).and_then(|options| match options {
        Some(options) => serve(&options),
        None => {
            println!("{USAGE}");
            Ok(DONE)
        }
    });
    exit(served, "relay serve")
}

/// `None` for `--help`.
fn parse(args: &mut Parser) -> Result<Option<Options>, Failure> {
    match args.next()? {
        Some(Arg::Value(command)) if command == "serve" => {}
        Some(Arg::Long("help") | Arg::Short('h')) => return Ok(None),
        Some(other) => return Err(other.unexpected().into()),
        None => return Err(wrong("which? kepler relay serve")),
    }
    let mut options = Options {
        port: PORT,
        lan: false,
        limits: Limits::DEFAULT,
    };
    while let Some(arg) = args.next()? {
        match arg {
            Arg::Long("help") | Arg::Short('h') => return Ok(None),
            Arg::Long("port") => options.port = args.value()?.parse()?,
            Arg::Long("lan") => options.lan = true,
            Arg::Long("rooms") => options.limits.rooms = args.value()?.parse()?,
            Arg::Long("peers") => options.limits.peers_per_room = args.value()?.parse()?,
            Arg::Long("rate") => options.limits.bytes_per_second = args.value()?.parse()?,
            Arg::Long("burst") => options.limits.burst = args.value()?.parse()?,
            other => return Err(other.unexpected().into()),
        }
    }
    Ok(Some(options))
}

fn serve(options: &Options) -> Result<u8, Failure> {
    let failed = |why: String| Failure(FAILED, why);
    let ip: IpAddr = if options.lan {
        Ipv4Addr::UNSPECIFIED.into()
    } else {
        Ipv4Addr::LOCALHOST.into()
    };
    // Connections that the loop hasn't taken yet count against the same limit as those that
    // wait for a seat: the listener closes those past it.
    let mut listener =
        Listener::bind_waiting(SocketAddr::new(ip, options.port), options.limits.pending)
            .map_err(|e| failed(format!("can't listen on {ip}:{}: {e}", options.port)))?;
    let port = listener
        .local_addr()
        .map_err(|e| failed(e.to_string()))?
        .port();
    let hash = hex(&listener.certificate_hash());
    let Limits {
        rooms,
        peers_per_room,
        bytes_per_second,
        burst,
        ..
    } = options.limits;
    println!(
        "the relay runs on https://127.0.0.1:{port}, for {rooms} rooms of at most \
         {peers_per_room} peers, {bytes_per_second} bytes a second each with bursts of {burst}"
    );
    if options.lan {
        match lan_address() {
            Some(lan) => {
                println!("it is reachable from the network: peers connect to https://{lan}:{port}")
            }
            None => println!(
                "it listens on every network of this machine, but none of them leads out: use \
                 its address and port {port}"
            ),
        }
    }
    println!("the certificate's SHA-256 is {hash}");

    let stop = Arc::new(AtomicBool::new(false));
    stop_on_signal(&stop).map_err(|e| failed(e.to_string()))?;
    let start = Instant::now();
    let now = || u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX);
    let mut relay: Relay<Connection> = Relay::new(options.limits);
    while !stop.load(SeqCst) {
        let mut accepted = listener.wait_accept(POLL);
        while let Some(connection) = accepted {
            // Too many wait for a seat: dropping it closes it.
            let _ = relay.add(connection, now());
            accepted = listener.accept();
        }
        relay.pump(now());
        relay.retain(|connection| !connection.is_closed());
        relay.let_go_slow(Connection::unsent);
    }
    let stats = relay.stats();
    println!(
        "the relay stopped: {} forwarded, {} dropped, {} joins refused, {} damaged, {} let go",
        stats.forwarded, stats.dropped, stats.refused, stats.damaged, stats.let_go
    );
    Ok(DONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Result<Option<Options>, String> {
        let mut parser = Parser::from_args(args.iter().copied());
        parse(&mut parser).map_err(|Failure(_, why)| why)
    }

    #[test]
    fn options_are_read() {
        assert_eq!(
            parsed(&["serve"]),
            Ok(Some(Options {
                port: 4434,
                lan: false,
                limits: Limits::DEFAULT
            }))
        );
        assert_eq!(
            parsed(&[
                "serve", "--port", "0", "--lan", "--rooms", "2", "--peers", "3", "--rate", "4",
                "--burst", "5"
            ]),
            Ok(Some(Options {
                port: 0,
                lan: true,
                limits: Limits {
                    rooms: 2,
                    peers_per_room: 3,
                    bytes_per_second: 4,
                    burst: 5,
                    ..Limits::DEFAULT
                }
            }))
        );
        assert_eq!(parsed(&["--help"]), Ok(None));
        assert_eq!(parsed(&["serve", "-h"]), Ok(None));
        assert_eq!(parsed(&[]), Err("which? kepler relay serve".to_owned()));
        assert!(parsed(&["run"]).is_err());
        assert!(parsed(&["serve", "--port", "x"]).is_err());
        assert!(parsed(&["serve", "--what"]).is_err());
    }
}
