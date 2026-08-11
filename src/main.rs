use std::net::SocketAddr;
use std::sync::Arc;
use dashmap::DashMap;
use tokio::net::UdpSocket;

const HEADER_SIZE: usize = 53;
const MAGIC_BYTES: &[u8; 4] = b"FOX9";
const MAX_PACKET_SIZE: usize = 2048;

#[derive(Clone, Default)]
struct Session {
    peer_a: Option<SocketAddr>,
    peer_b: Option<SocketAddr>,
}

struct RelayServer {
    socket: Arc<UdpSocket>,
    sessions: Arc<DashMap<u64, Session>>,
}

impl RelayServer {
    pub fn new(socket: UdpSocket) -> Self {
        Self {
            socket: Arc::new(socket),
            sessions: Arc::new(DashMap::new()),
        }
    }

    pub async fn run_loop(self) -> std::io::Result<()> {
        let mut buffer = [0u8; MAX_PACKET_SIZE];

        loop {
            let (amt, src) = self.socket.recv_from(&mut buffer).await?;

            if amt < HEADER_SIZE || &buffer[0..4] != MAGIC_BYTES {
                continue;
            }

            let session_id = u64::from_be_bytes(buffer[5..13].try_into().unwrap());
            // let packet_type = buffer[4]; // still available for future use

            // Compute `dest` and then let the DashMap guard drop before
            // the `.await` below -- DashMap's entry guard holds an
            // internal shard lock, and (because it implements Drop) NLL
            // keeps it alive until end-of-scope, not last-use. Holding it
            // across an .await is harmless today since this loop is
            // fully serial, but would become a real bottleneck the
            // moment per-packet concurrency (e.g. tokio::spawn) is added.
            let dest = {
                let mut entry = self.sessions.entry(session_id).or_default();
                let session = entry.value_mut();

                // Register the sender if we don't know them yet
                if session.peer_a.is_none() {
                    session.peer_a = Some(src);
                    None // first packet just registers, nothing to forward
                } else {
                    if session.peer_b.is_none() && session.peer_a != Some(src) {
                        session.peer_b = Some(src);
                    }

                    // Determine the other side
                    if Some(src) == session.peer_a {
                        session.peer_b
                    } else if Some(src) == session.peer_b {
                        session.peer_a
                    } else {
                        // Third party trying to join an existing session - ignore for now
                        None
                    }
                }
            }; // <-- entry guard dropped here, before any .await

            if let Some(dest) = dest {
                let _ = self.socket.send_to(&buffer[..amt], dest).await;
            }
        }
    }
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let socket = UdpSocket::bind("0.0.0.0:8080").await?;
    let relay = RelayServer::new(socket);

    println!("FOX9 Relay listening on 0.0.0.0:8080");
    relay.run_loop().await
}
