use std::net::SocketAddr;
use std::time::Instant;

pub const SESSION_TIMEOUT_SECS: u64 = 60;

#[derive(Debug)]
pub struct Session {
    pub peer_a: Option<SocketAddr>,
    pub peer_b: Option<SocketAddr>,
    pub last_seen: Instant,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            peer_a: None,
            peer_b: None,
            last_seen: Instant::now(),
        }
    }
}

impl Session {
    pub fn is_expired(&self) -> bool {
        self.last_seen.elapsed().as_secs() >= SESSION_TIMEOUT_SECS
    }

    pub fn touch(&mut self) {
        self.last_seen = Instant::now();
    }

    pub fn register_peer(&mut self, peer: SocketAddr) -> bool {
        if self.peer_a.is_none() {
            self.peer_a = Some(peer);
            return true;
        }

        if self.peer_a == Some(peer) || self.peer_b == Some(peer) {
            return true;
        }

        if self.peer_b.is_none() {
            self.peer_b = Some(peer);
            return true;
        }

        false
    }

    pub fn destination_for(&self, source: SocketAddr) -> Option<SocketAddr> {
        if self.peer_a == Some(source) {
            self.peer_b
        } else if self.peer_b == Some(source) {
            self.peer_a
        } else {
            None
        }
    }

    pub fn remove_peer(&mut self, peer: SocketAddr) {
        if self.peer_a == Some(peer) {
            self.peer_a = None;
        }

        if self.peer_b == Some(peer) {
            self.peer_b = None;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.peer_a.is_none() && self.peer_b.is_none()
    }
}
