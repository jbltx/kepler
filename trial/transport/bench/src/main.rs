mod browser;
mod relay;
mod rtc;
mod stats;
mod tcp;

use stats::{Rec, HZ, SIZE};
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

pub struct Cfg {
    pub n: usize,
    pub delay: Duration,
    pub loss: f64,
    pub seed: u64,
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mode = a[1].clone();
    let loss: f64 = a.get(2).map(|s| s.parse().unwrap()).unwrap_or(0.02);
    let delay_ms: u64 = a.get(3).map(|s| s.parse().unwrap()).unwrap_or(20);
    let n: usize = a.get(4).map(|s| s.parse().unwrap()).unwrap_or(1800);
    let seed: u64 = a.get(5).map(|s| s.parse().unwrap()).unwrap_or(1);
    let cfg = Cfg { n, delay: Duration::from_millis(delay_ms), loss, seed };
    let base = 2.0 * delay_ms as f64;
    if mode == "browser" {
        let ip: std::net::IpAddr = a[6].parse().unwrap();
        browser::run(&cfg, ip, &a[7]);
        return;
    }
    let rec = Rec::new(n);
    match mode.as_str() {
        "udp" => udp(&cfg, &rec),
        "wt-dgram" | "wt-stream" | "wt-uni" => wt(&cfg, &rec, &mode),
        "rtc-unrel" | "rtc-rel" | "rtc-unord" => rtc::run(&cfg, &rec, &mode),
        "tcp" => tcp::run(&cfg, &rec),
        _ => panic!("mode"),
    }
    rec.report(&format!("{mode} loss={loss} d={delay_ms}"), base);
}

/// Sends n messages at HZ, then waits for stragglers.
pub fn pace(cfg: &Cfg, rec: &Rec, mut send: impl FnMut([u8; SIZE])) {
    let start = Instant::now();
    for seq in 0..cfg.n as u64 {
        let at = start + Duration::from_nanos(seq * 1_000_000_000 / HZ);
        let now = Instant::now();
        if at > now {
            std::thread::sleep(at - now);
        }
        send(rec.msg(seq));
    }
    std::thread::sleep(Duration::from_secs(3));
}

fn udp(cfg: &Cfg, rec: &Rec) {
    let server = UdpSocket::bind("127.0.0.1:0").unwrap();
    let saddr = server.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut buf = [0u8; 2048];
        loop {
            let (k, from) = server.recv_from(&mut buf).unwrap();
            server.send_to(&buf[..k], from).unwrap();
        }
    });
    let (raddr, _, _) = relay::start(saddr, cfg.delay, cfg.loss, cfg.seed);
    let c = UdpSocket::bind("127.0.0.1:0").unwrap();
    c.connect(raddr).unwrap();
    let c2 = c.try_clone().unwrap();
    let r2 = rec.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 2048];
        while let Ok(k) = c2.recv(&mut buf) {
            r2.got(&buf[..k]);
        }
    });
    pace(cfg, rec, |m| {
        c.send(&m).unwrap();
    });
}

fn wt(cfg: &Cfg, rec: &Rec, mode: &str) {
    use wtransport::{ClientConfig, Endpoint, Identity, ServerConfig};
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mode = mode.to_string();
    let (raddr, conn) = rt.block_on(async {
        let identity = Identity::self_signed(["localhost", "127.0.0.1"]).unwrap();
        let sc = ServerConfig::builder()
            .with_bind_address(SocketAddr::from(([127, 0, 0, 1], 0)))
            .with_identity(identity)
            .keep_alive_interval(Some(Duration::from_secs(3)))
            .build();
        let server = Endpoint::server(sc).unwrap();
        let saddr = server.local_addr().unwrap();
        let m2 = mode.clone();
        tokio::spawn(async move {
            let conn = server.accept().await.await.unwrap().accept().await.unwrap();
            match m2.as_str() {
                "wt-dgram" => loop {
                    let d = conn.receive_datagram().await.unwrap();
                    conn.send_datagram(d.payload()).unwrap();
                },
                "wt-stream" => {
                    let (mut s, mut r) = conn.accept_bi().await.unwrap();
                    let mut buf = [0u8; SIZE];
                    loop {
                        r.read_exact(&mut buf).await.unwrap();
                        s.write_all(&buf).await.unwrap();
                    }
                }
                _ => loop {
                    let mut r = conn.accept_uni().await.unwrap();
                    let conn = conn.clone();
                    tokio::spawn(async move {
                        let mut buf = [0u8; SIZE];
                        r.read_exact(&mut buf).await.unwrap();
                        let mut s = conn.open_uni().await.unwrap().await.unwrap();
                        s.write_all(&buf).await.unwrap();
                        let _ = s.finish().await;
                    });
                },
            }
        });
        let (raddr, _, _) = relay::start(saddr, cfg.delay, cfg.loss, cfg.seed);
        let cc = ClientConfig::builder()
            .with_bind_default()
            .with_no_cert_validation()
            .keep_alive_interval(Some(Duration::from_secs(3)))
            .build();
        let conn = Endpoint::client(cc)
            .unwrap()
            .connect(format!("https://127.0.0.1:{}/", raddr.port()))
            .await
            .unwrap();
        (raddr, conn)
    });
    let _ = raddr;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<[u8; SIZE]>();
    let r2 = rec.clone();
    let c2 = conn.clone();
    let m2 = mode.clone();
    rt.spawn(async move {
        match m2.as_str() {
            "wt-dgram" => {
                let c3 = c2.clone();
                tokio::spawn(async move {
                    loop {
                        let d = c3.receive_datagram().await.unwrap();
                        r2.got(d.payload().as_ref());
                    }
                });
                while let Some(m) = rx.recv().await {
                    c2.send_datagram(m).unwrap();
                }
            }
            "wt-stream" => {
                let (mut s, mut r) = c2.open_bi().await.unwrap().await.unwrap();
                tokio::spawn(async move {
                    let mut buf = [0u8; SIZE];
                    loop {
                        r.read_exact(&mut buf).await.unwrap();
                        r2.got(&buf);
                    }
                });
                while let Some(m) = rx.recv().await {
                    s.write_all(&m).await.unwrap();
                }
            }
            _ => {
                let c3 = c2.clone();
                tokio::spawn(async move {
                    loop {
                        let mut r = c3.accept_uni().await.unwrap();
                        let r2 = r2.clone();
                        tokio::spawn(async move {
                            let mut buf = [0u8; SIZE];
                            r.read_exact(&mut buf).await.unwrap();
                            r2.got(&buf);
                        });
                    }
                });
                while let Some(m) = rx.recv().await {
                    let c4 = c2.clone();
                    tokio::spawn(async move {
                        let mut s = c4.open_uni().await.unwrap().await.unwrap();
                        s.write_all(&m).await.unwrap();
                        let _ = s.finish().await;
                    });
                }
            }
        }
    });
    pace(cfg, rec, |m| tx.send(m).unwrap());
    drop(conn);
}
