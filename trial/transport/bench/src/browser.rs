//! Serves a page on http://localhost that measures WebSocket, WebTransport and WebRTC from the
//! browser against our servers, through the lossy relay for the UDP ones.
use crate::{relay, rtc, stats::Rec, Cfg};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, UdpSocket};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("page.html");

pub fn run(cfg: &Cfg, ip: IpAddr, tests: &str) {
    // WebSocket echo, straight TCP: the relay can't drop TCP segments.
    let wsl = TcpListener::bind(SocketAddr::new(ip, 0)).unwrap();
    let ws_port = wsl.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in wsl.incoming() {
            let s = s.unwrap();
            s.set_nodelay(true).unwrap();
            std::thread::spawn(move || {
                let mut ws = tungstenite::accept(s).unwrap();
                while let Ok(m) = ws.read() {
                    if m.is_binary() && ws.send(m).is_err() {
                        return;
                    }
                }
            });
        }
    });

    // WebTransport echo: datagrams, and 64-byte messages on bidirectional streams.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (wt_port, hash) = rt.block_on(async {
        use wtransport::{Endpoint, Identity, ServerConfig};
        let id = Identity::self_signed(["localhost", &ip.to_string()]).unwrap();
        let hash = id.certificate_chain().as_slice()[0].hash();
        let sc = ServerConfig::builder().with_bind_address(SocketAddr::new(ip, 0)).with_identity(id).build();
        let server = Endpoint::server(sc).unwrap();
        let saddr = server.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok(req) = server.accept().await.await else { continue };
                let Ok(conn) = req.accept().await else { continue };
                let c2 = conn.clone();
                tokio::spawn(async move {
                    while let Ok(d) = c2.receive_datagram().await {
                        let _ = c2.send_datagram(d.payload());
                    }
                });
                tokio::spawn(async move {
                    while let Ok((mut s, mut r)) = conn.accept_bi().await {
                        tokio::spawn(async move {
                            let mut b = [0u8; 64];
                            while r.read_exact(&mut b).await.is_ok() {
                                if s.write_all(&b).await.is_err() {
                                    return;
                                }
                            }
                        });
                    }
                });
            }
        });
        let (ra, _, _) = relay::start(saddr, cfg.delay, cfg.loss, cfg.seed);
        (ra.port(), hash)
    });
    let hash_hex: String = hash.as_ref().iter().map(|b| format!("{b:02x}")).collect();

    let http = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = http.local_addr().unwrap().port();
    println!("open http://localhost:{port}/");
    let want = tests.split(',').count();
    let mut done = 0;
    let t0 = Instant::now();
    for s in http.incoming() {
        let mut s = s.unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        let mut len = 0;
        loop {
            let mut h = String::new();
            r.read_line(&mut h).unwrap();
            if h.trim().is_empty() {
                break;
            }
            if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                len = v.trim().parse().unwrap();
            }
        }
        let mut body = vec![0u8; len];
        r.read_exact(&mut body).unwrap();
        let body = String::from_utf8(body).unwrap();
        let path = line.split(' ').nth(1).unwrap_or("/").to_string();
        let (ctype, reply) = if path == "/" {
            let page = PAGE
                .replace("$IP", &ip.to_string())
                .replace("$WS", &ws_port.to_string())
                .replace("$WT", &wt_port.to_string())
                .replace("$HASH", &hash_hex)
                .replace("$TESTS", tests)
                .replace("$N", &cfg.n.to_string());
            ("text/html", page)
        } else if path == "/offer" {
            ("text/plain", rtc_answer(cfg, ip, &body))
        } else if let Some(name) = path.strip_prefix("/result?") {
            report(cfg, name, &body);
            done += 1;
            ("text/plain", String::new())
        } else if let Some(msg) = path.strip_prefix("/log?") {
            eprintln!("page: {msg} {body}");
            ("text/plain", String::new())
        } else {
            ("text/plain", String::new())
        };
        let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
        if done == want || t0.elapsed() > Duration::from_secs(600) {
            break;
        }
    }
}

fn rtc_answer(cfg: &Cfg, ip: IpAddr, offer: &str) -> String {
    use str0m::{change::SdpOffer, Candidate, Rtc};
    str0m::crypto::from_feature_flags().install_process_default();
    let ss = UdpSocket::bind(SocketAddr::new(ip, 0)).unwrap();
    let saddr = ss.local_addr().unwrap();
    let (ra, _, _) = relay::start(saddr, cfg.delay, cfg.loss, cfg.seed);
    let mut server = Rtc::new(Instant::now());
    server.add_local_candidate(Candidate::host(saddr, "udp").unwrap());
    let answer = server.sdp_api().accept_offer(SdpOffer::from_sdp_string(offer).unwrap()).unwrap();
    let answer = answer.to_sdp_string().replace(&format!(" {} typ", saddr.port()), &format!(" {} typ", ra.port()));
    let (tx, rx) = mpsc::channel();
    rtc::reader(&ss, tx);
    std::thread::spawn(move || rtc::drive(server, ss, rx, true, None, None));
    answer
}

fn report(cfg: &Cfg, name: &str, body: &str) {
    let rec = Rec::new(cfg.n);
    {
        let mut r = rec.rtt.lock().unwrap();
        for (i, v) in body.split(',').enumerate() {
            if i < r.len() {
                r[i] = v.parse().ok();
            }
        }
    }
    rec.report(&format!("firefox {name} loss={}", cfg.loss), 2.0 * cfg.delay.as_millis() as f64);
}
