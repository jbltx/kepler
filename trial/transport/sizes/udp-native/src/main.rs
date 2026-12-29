fn main() {
    let s = std::net::UdpSocket::bind("127.0.0.1:9000").unwrap();
    let mut b = [0u8; 2048];
    loop {
        let (n, f) = s.recv_from(&mut b).unwrap();
        s.send_to(&b[..n], f).unwrap();
    }
}
