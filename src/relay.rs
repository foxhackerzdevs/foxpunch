use std::sync::Arc;
use std::time::Duration;

use dashmap::DashMap;
use tokio::net::UdpSocket;
use tokio::time;

use crate::protocol::{parse_packet, PacketType, MAX_PACKET_SIZE};
use crate::session::Session;

pub struct RelayServer {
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

    pub async fn run(self) -> std::io::Result<()> {
        let cleanup_sessions = Arc::clone(&self.sessions);

        tokio::spawn(async move {
            let mut interval = time::interval(Duration::from_secs(10));

            loop {
                interval.tick().await;

                let expired: Vec<u64> = cleanup_sessions
                    .iter()
                    .filter(|entry| entry.value().is_expired())
                    .map(|entry| *entry.key())
                    .collect();

                for session_id in expired {
                    cleanup_sessions.remove(&session_id);
                }
            }
        });

        let mut buffer = [0u8; MAX_PACKET_SIZE];

        loop {
            let (amount, source) = self.socket.recv_from(&mut buffer).await?;

            let Some(packet) = parse_packet(&buffer[..amount]) else {
                continue;
            };

            match packet.packet_type {
                PacketType::Register => {
                    self.handle_register(packet.session_id, source);
                }

                PacketType::Data => {
                    self.handle_data(packet.session_id, source, &buffer[..amount])
                        .await;
                }

                PacketType::Close => {
                    self.handle_close(packet.session_id, source);
                }
            }
        }
    }

    fn handle_register(&self, session_id: u64, source: std::net::SocketAddr) {
        let mut entry = self.sessions.entry(session_id).or_default();
        let session = entry.value_mut();

        if session.register_peer(source) {
            session.touch();
        }
    }

    async fn handle_data(
        &self,
        session_id: u64,
        source: std::net::SocketAddr,
        packet: &[u8],
    ) {
        let destination = {
            let mut entry = match self.sessions.get_mut(&session_id) {
                Some(entry) => entry,
                None => return,
            };

            let session = entry.value_mut();

            if session.is_expired() {
                return;
            }

            if session.peer_a != Some(source) && session.peer_b != Some(source) {
                return;
            }

            session.touch();

            session.destination_for(source)
        };

        if let Some(destination) = destination {
            let _ = self.socket.send_to(packet, destination).await;
        }
    }

    fn handle_close(&self, session_id: u64, source: std::net::SocketAddr) {
        let should_remove = {
            let mut entry = match self.sessions.get_mut(&session_id) {
                Some(entry) => entry,
                None => return,
            };

            let session = entry.value_mut();

            if session.peer_a != Some(source) && session.peer_b != Some(source) {
                return;
            }

            session.remove_peer(source);

            session.is_empty()
        };

        if should_remove {
            self.sessions.remove(&session_id);
        }
    }
}
