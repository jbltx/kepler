use std::io::Read;
use std::net::UdpSocket;
use std::time::Instant;
use str0m::change::SdpOffer;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};
fn main() {
    str0m::crypto::from_feature_flags().install_process_default();
    let sock = UdpSocket::bind("127.0.0.1:9000").unwrap();
    let local = sock.local_addr().unwrap();
    let mut rtc = Rtc::new(Instant::now());
    rtc.add_local_candidate(Candidate::host(local, "udp").unwrap());
    let mut o = String::new();
    std::io::stdin().read_to_string(&mut o).unwrap();
    let answer = rtc.sdp_api().accept_offer(SdpOffer::from_sdp_string(&o).unwrap()).unwrap();
    println!("{}", answer.to_sdp_string());
    let mut buf = vec![0u8; 2048];
    let mut echo = vec![];
    loop {
        let t = loop {
            match rtc.poll_output().unwrap() {
                Output::Timeout(t) => break t,
                Output::Transmit(t) => { sock.send_to(&t.contents, t.destination).unwrap(); }
                Output::Event(Event::ChannelData(d)) => echo.push((d.id, d.data)),
                Output::Event(_) => {}
            }
        };
        if let Some((id, d)) = echo.pop() {
            rtc.channel(id).unwrap().write(true, &d).unwrap();
            continue;
        }
        let w = t.saturating_duration_since(Instant::now()).max(std::time::Duration::from_millis(1));
        sock.set_read_timeout(Some(w)).unwrap();
        let input = match sock.recv_from(&mut buf) {
            Ok((n, source)) => Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination: local, contents: buf[..n].try_into().unwrap() }),
            Err(_) => Input::Timeout(Instant::now()),
        };
        rtc.handle_input(input).unwrap();
    }
}
