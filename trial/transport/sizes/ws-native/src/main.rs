fn main() {
    let l = std::net::TcpListener::bind("127.0.0.1:9000").unwrap();
    for s in l.incoming() {
        let s = s.unwrap();
        s.set_nodelay(true).unwrap();
        let mut ws = tungstenite::accept(s).unwrap();
        while let Ok(m) = ws.read() {
            if m.is_binary() {
                ws.send(m).unwrap();
            }
        }
    }
}
