use crate::{relay, stats::Rec, stats::SIZE, Cfg};
use std::net::{SocketAddr, UdpSocket};
use std::sync::mpsc;
use std::time::Instant;
use str0m::change::{SdpAnswer, SdpOffer};
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

pub enum Ev {
    Net(Vec<u8>, SocketAddr),
    App([u8; SIZE]),
}

pub fn reader(sock: &UdpSocket, tx: mpsc::Sender<Ev>) {
    let s = sock.try_clone().unwrap();
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 2048];
        loop {
            let (n, from) = s.recv_from(&mut buf).unwrap();
            if tx.send(Ev::Net(buf[..n].to_vec(), from)).is_err() {
                return;
            }
        }
    });
}

/// Drives one peer. `echo` sends each message back; otherwise it records it.
pub fn drive(mut rtc: Rtc, sock: UdpSocket, rx: mpsc::Receiver<Ev>, echo: bool, rec: Option<Rec>, ready: Option<mpsc::Sender<()>>) {
    let local = sock.local_addr().unwrap();
    let mut chan: Option<ChannelId> = None;
    let mut pending: Vec<[u8; SIZE]> = vec![];
    loop {
        let timeout = loop {
            match rtc.poll_output().unwrap() {
                Output::Timeout(t) => break t,
                Output::Transmit(t) => {
                    sock.send_to(&t.contents, t.destination).unwrap();
                }
                Output::Event(e) => match e {
                    Event::ChannelOpen(id, _) => {
                        chan = Some(id);
                        if let Some(r) = &ready {
                            r.send(()).unwrap();
                        }
                    }
                    Event::ChannelData(d) => {
                        if echo {
                            pending.push(d.data[..SIZE].try_into().unwrap());
                        } else if let Some(r) = &rec {
                            r.got(&d.data);
                        }
                    }
                    _ => {}
                },
            }
        };
        if let (Some(id), Some(m)) = (chan, pending.pop()) {
            rtc.channel(id).unwrap().write(true, &m).unwrap();
            continue;
        }
        let wait = timeout.saturating_duration_since(Instant::now());
        let got = rx.recv_timeout(wait);
        let input = match &got {
            Ok(Ev::Net(buf, source)) => Input::Receive(
                Instant::now(),
                Receive { proto: Protocol::Udp, source: *source, destination: local, contents: buf.as_slice().try_into().unwrap() },
            ),
            Ok(Ev::App(m)) => {
                pending.insert(0, *m);
                Input::Timeout(Instant::now())
            }
            Err(mpsc::RecvTimeoutError::Timeout) => Input::Timeout(Instant::now()),
            Err(_) => return,
        };
        rtc.handle_input(input).unwrap();
    }
}

pub fn run(cfg: &Cfg, rec: &Rec, mode: &str) {
    str0m::crypto::from_feature_flags().install_process_default();
    let cs = UdpSocket::bind("127.0.0.1:0").unwrap();
    let ss = UdpSocket::bind("127.0.0.1:0").unwrap();
    let (caddr, saddr) = (cs.local_addr().unwrap(), ss.local_addr().unwrap());
    let (raddr, _, rb) = relay::start(saddr, cfg.delay, cfg.loss, cfg.seed);

    let now = Instant::now();
    let mut client = Rtc::new(now);
    let mut server = Rtc::new(now);
    client.add_local_candidate(Candidate::host(caddr, "udp").unwrap());
    server.add_local_candidate(Candidate::host(saddr, "udp").unwrap());

    let (ordered, reliability) = match mode {
        "rtc-unrel" => (false, Reliability::MaxRetransmits { retransmits: 0 }),
        "rtc-unord" => (false, Reliability::Reliable),
        _ => (true, Reliability::Reliable),
    };
    let mut change = client.sdp_api();
    change.add_channel_with_config(ChannelConfig { label: "game".into(), ordered, reliability, ..Default::default() });
    let (offer, pend) = change.apply().unwrap();
    // The server must see the client where the relay sends from, and the reverse. The relay's
    // server side is not known here, so the server learns it as a peer-reflexive candidate.
    let offer = offer.to_sdp_string().replace(&format!(" {} typ", caddr.port()), &format!(" {} typ", rb.port()));
    let offer = SdpOffer::from_sdp_string(&offer).unwrap();
    let answer = server.sdp_api().accept_offer(offer).unwrap();
    let answer = answer.to_sdp_string().replace(&format!(" {} typ", saddr.port()), &format!(" {} typ", raddr.port()));
    client.sdp_api().accept_answer(pend, SdpAnswer::from_sdp_string(&answer).unwrap()).unwrap();

    let (stx, srx) = mpsc::channel();
    reader(&ss, stx);
    std::thread::spawn(move || drive(server, ss, srx, true, None, None));

    let (ctx, crx) = mpsc::channel();
    reader(&cs, ctx.clone());
    let (rtx, rrx) = mpsc::channel();
    let r2 = rec.clone();
    std::thread::spawn(move || drive(client, cs, crx, false, Some(r2), Some(rtx)));
    rrx.recv().unwrap();
    crate::pace(cfg, rec, |m| ctx.send(Ev::App(m)).unwrap());
}
