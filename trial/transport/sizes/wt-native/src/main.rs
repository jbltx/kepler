use wtransport::{Endpoint, Identity, ServerConfig};
#[tokio::main]
async fn main() {
    let id = Identity::self_signed(["localhost"]).unwrap();
    let c = ServerConfig::builder().with_bind_default(9000).with_identity(id).build();
    let s = Endpoint::server(c).unwrap();
    loop {
        let conn = s.accept().await.await.unwrap().accept().await.unwrap();
        tokio::spawn(async move {
            while let Ok(d) = conn.receive_datagram().await {
                let _ = conn.send_datagram(d.payload());
            }
        });
    }
}
