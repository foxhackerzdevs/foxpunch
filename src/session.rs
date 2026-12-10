use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

/// Default idle time after which a session is dropped.
pub const SESSION_TIMEOUT_SECS: u64 = 60;

#[derive(Debug)]
pub struct Session {
    /// The address that created the session; used to enforce the per-address limit.
    pub owner: IpAddr,
    pub peer_a: Option<SocketAddr>,
    pub peer_b: Option<SocketAddr>,
    pub last_seen: Instant,
}

impl Session {
    pub fn new(owner: IpAddr) -> Self {
        Self {
            owner,
            peer_a: None,
            peer_b: None,
            last_seen: Instant::now(),
        }
    }

    pub fn is_expired(&self, timeout: Duration) -> bool {
        self.last_seen.elapsed() >= timeout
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

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    fn session() -> Session {
        Session::new(IpAddr::from([127, 0, 0, 1]))
    }

    #[test]
    fn first_two_peers_register_and_a_third_is_refused() {
        let mut s = session();
        assert!(s.register_peer(addr(1)));
        assert!(s.register_peer(addr(2)));
        assert!(!s.register_peer(addr(3)));
        assert_eq!((s.peer_a, s.peer_b), (Some(addr(1)), Some(addr(2))));
    }

    #[test]
    fn registering_the_same_peer_again_is_harmless() {
        let mut s = session();
        assert!(s.register_peer(addr(1)));
        assert!(s.register_peer(addr(1)));
        assert_eq!(
            s.peer_b, None,
            "the same address must not fill the second slot"
        );
        assert!(s.register_peer(addr(2)));
        assert!(s.register_peer(addr(2)));
    }

    #[test]
    fn destination_is_the_other_peer_and_never_for_strangers() {
        let mut s = session();
        s.register_peer(addr(1));
        assert_eq!(s.destination_for(addr(1)), None, "no second peer yet");
        s.register_peer(addr(2));
        assert_eq!(s.destination_for(addr(1)), Some(addr(2)));
        assert_eq!(s.destination_for(addr(2)), Some(addr(1)));
        assert_eq!(s.destination_for(addr(3)), None);
    }

    #[test]
    fn removing_peers_empties_the_session() {
        let mut s = session();
        s.register_peer(addr(1));
        s.register_peer(addr(2));
        s.remove_peer(addr(3));
        assert!(!s.is_empty());
        s.remove_peer(addr(1));
        assert!(!s.is_empty());
        s.remove_peer(addr(2));
        assert!(s.is_empty());
    }

    #[test]
    fn expiry_follows_the_idle_time_and_touch_resets_it() {
        let mut s = session();
        let timeout = Duration::from_millis(80);
        assert!(!s.is_expired(timeout));
        std::thread::sleep(Duration::from_millis(120));
        assert!(s.is_expired(timeout));
        s.touch();
        assert!(!s.is_expired(timeout));
    }
}
