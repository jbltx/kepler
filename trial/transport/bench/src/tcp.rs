//! TCP under loss without root: smoltcp's TCP, its IP packets carried in UDP datagrams through
//! the relay. Its minimum RTO is set to Linux's 200 ms. A WebSocket frame adds 2 to 14 bytes to
//! each message and changes nothing in the timing, so the trial sends plain 64-byte messages.
use crate::{relay, stats::Rec, stats::SIZE, Cfg};
use smoltcp::iface::{Config, Interface, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium};
use smoltcp::socket::tcp;
use smoltcp::time::Instant as SInstant;
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr};
use std::collections::VecDeque;
use std::net::{SocketAddr, UdpSocket};
use std::sync::mpsc;
use std::time::{Duration, Instant};

enum Ev {
    Net(Vec<u8>),
    App([u8; SIZE]),
}

struct Dev {
    sock: UdpSocket,
    to: SocketAddr,
    rx: VecDeque<Vec<u8>>,
}
struct Rx(Vec<u8>);
struct Tx<'a>(&'a UdpSocket, SocketAddr);
impl smoltcp::phy::RxToken for Rx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}
impl smoltcp::phy::TxToken for Tx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut b = vec![0u8; len];
        let r = f(&mut b);
        self.0.send_to(&b, self.1).unwrap();
        r
    }
}
impl Device for Dev {
    type RxToken<'a> = Rx;
    type TxToken<'a> = Tx<'a>;
    fn receive(&mut self, _: SInstant) -> Option<(Rx, Tx<'_>)> {
        let p = self.rx.pop_front()?;
        Some((Rx(p), Tx(&self.sock, self.to)))
    }
    fn transmit(&mut self, _: SInstant) -> Option<Tx<'_>> {
        Some(Tx(&self.sock, self.to))
    }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ip;
        c.max_transmission_unit = 1400;
        c
    }
}

fn side(sock: UdpSocket, to: SocketAddr, ip: [u8; 4], server: bool, rx: mpsc::Receiver<Ev>, rec: Option<Rec>, ready: Option<mpsc::Sender<()>>) {
    let t0 = Instant::now();
    let now = || SInstant::from_micros(t0.elapsed().as_micros() as i64);
    let mut dev = Dev { sock, to, rx: VecDeque::new() };
    let mut iface = Interface::new(Config::new(HardwareAddress::Ip), &mut dev, now());
    iface.update_ip_addrs(|a| a.push(IpCidr::new(IpAddress::v4(ip[0], ip[1], ip[2], ip[3]), 24)).unwrap());
    let mut s = tcp::Socket::new(tcp::SocketBuffer::new(vec![0; 65536]), tcp::SocketBuffer::new(vec![0; 65536]));
    s.set_nagle_enabled(false);
    if server {
        s.listen(9000).unwrap();
    } else {
        s.connect(iface.context(), (IpAddress::v4(10, 0, 0, 1), 9000), 40000).unwrap();
    }
    let mut set = SocketSet::new(vec![]);
    let h = set.add(s);
    let mut out: VecDeque<u8> = VecDeque::new();
    let mut inb: Vec<u8> = vec![];
    let mut was_ready = false;
    loop {
        iface.poll(now(), &mut dev, &mut set);
        let s = set.get_mut::<tcp::Socket>(h);
        if s.may_send() && !was_ready {
            was_ready = true;
            if let Some(r) = &ready {
                r.send(()).unwrap();
            }
        }
        let mut changed = false;
        while s.can_recv() {
            let mut b = [0u8; 4096];
            let k = s.recv_slice(&mut b).unwrap();
            if k == 0 {
                break;
            }
            inb.extend_from_slice(&b[..k]);
        }
        while inb.len() >= SIZE {
            let m: Vec<u8> = inb.drain(..SIZE).collect();
            if server {
                out.extend(m);
            } else if let Some(r) = &rec {
                r.got(&m);
            }
        }
        if !out.is_empty() && s.can_send() {
            let (a, _) = out.as_slices();
            let k = s.send_slice(a).unwrap();
            out.drain(..k);
            changed = k > 0;
        }
        if changed {
            continue;
        }
        let wait = iface.poll_delay(now(), &set).map(|d| Duration::from_micros(d.total_micros())).unwrap_or(Duration::from_millis(100));
        match rx.recv_timeout(wait) {
            Ok(Ev::Net(p)) => dev.rx.push_back(p),
            Ok(Ev::App(m)) => out.extend(m),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return,
        }
        while let Ok(e) = rx.try_recv() {
            match e {
                Ev::Net(p) => dev.rx.push_back(p),
                Ev::App(m) => out.extend(m),
            }
        }
    }
}

fn reader(sock: &UdpSocket, tx: mpsc::Sender<Ev>) {
    let s = sock.try_clone().unwrap();
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 2048];
        loop {
            let n = s.recv(&mut buf).unwrap();
            if tx.send(Ev::Net(buf[..n].to_vec())).is_err() {
                return;
            }
        }
    });
}

pub fn run(cfg: &Cfg, rec: &Rec) {
    let cs = UdpSocket::bind("127.0.0.1:0").unwrap();
    let ss = UdpSocket::bind("127.0.0.1:0").unwrap();
    let saddr = ss.local_addr().unwrap();
    let (ra, _, rb) = relay::start(saddr, cfg.delay, cfg.loss, cfg.seed);
    let (stx, srx) = mpsc::channel();
    reader(&ss, stx);
    std::thread::spawn(move || side(ss, rb, [10, 0, 0, 1], true, srx, None, None));
    let (ctx, crx) = mpsc::channel();
    reader(&cs, ctx.clone());
    let (rtx, rrx) = mpsc::channel();
    let r2 = rec.clone();
    std::thread::spawn(move || side(cs, ra, [10, 0, 0, 2], false, crx, Some(r2), Some(rtx)));
    rrx.recv().unwrap();
    crate::pace(cfg, rec, |m| ctx.send(Ev::App(m)).unwrap());
}
