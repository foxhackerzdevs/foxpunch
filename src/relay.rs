use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use dashmap::mapref::entry::Entry;
use dashmap::DashMap;
use tokio::net::UdpSocket;
use tokio::time;

use crate::protocol::{parse_packet, PacketType, MAX_PACKET_SIZE};
use crate::session::{Session, SESSION_TIMEOUT_SECS};

pub const DEFAULT_MAX_SESSIONS: usize = 100_000;
pub const DEFAULT_MAX_SESSIONS_PER_IP: usize = 128;

/// After this many receive errors in a row the relay stops instead of spinning.
const MAX_CONSECUTIVE_RECV_ERRORS: u32 = 100;

#[derive(Debug, Clone)]
pub struct RelayConfig {
    /// Idle time after which a session is dropped.
    pub session_timeout: Duration,
    /// How often expired sessions are swept.
    pub cleanup_interval: Duration,
    /// Most sessions held at once; further Register packets are ignored. 0 = unlimited.
    pub max_sessions: usize,
    /// Most sessions one source IP address may create. 0 = unlimited.
    pub max_sessions_per_ip: usize,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            session_timeout: Duration::from_secs(SESSION_TIMEOUT_SECS),
            cleanup_interval: Duration::from_secs(10),
            max_sessions: DEFAULT_MAX_SESSIONS,
            max_sessions_per_ip: DEFAULT_MAX_SESSIONS_PER_IP,
        }
    }
}

#[derive(Default)]
struct Stats {
    refused_global: AtomicU64,
    refused_per_ip: AtomicU64,
    oversized: AtomicU64,
    recv_errors: AtomicU64,
}

/// Everything except the socket, so the session logic can be tested without networking.
struct Shared {
    config: RelayConfig,
    sessions: DashMap<u64, Session>,
    /// Sessions created per source IP address.
    per_ip: DashMap<IpAddr, usize>,
    /// Kept by hand: `DashMap::len()` locks every shard and would deadlock when called while
    /// holding an entry, which is exactly where the limit has to be checked.
    session_count: AtomicUsize,
    stats: Stats,
}

impl Shared {
    fn new(config: RelayConfig) -> Self {
        Self {
            config,
            sessions: DashMap::new(),
            per_ip: DashMap::new(),
            session_count: AtomicUsize::new(0),
            stats: Stats::default(),
        }
    }

    /// Decide whether a new session for `ip` may be created, and count it if so.
    fn admit(&self, ip: IpAddr) -> bool {
        let config = &self.config;

        if config.max_sessions != 0
            && self.session_count.load(Ordering::Relaxed) >= config.max_sessions
        {
            self.stats.refused_global.fetch_add(1, Ordering::Relaxed);
            return false;
        }

        {
            let mut count = self.per_ip.entry(ip).or_insert(0);
            if config.max_sessions_per_ip != 0 && *count >= config.max_sessions_per_ip {
                self.stats.refused_per_ip.fetch_add(1, Ordering::Relaxed);
                return false;
            }
            *count += 1;
        }

        self.session_count.fetch_add(1, Ordering::Relaxed);
        true
    }

    /// Undo `admit` for a session that has been removed.
    fn release(&self, ip: IpAddr) {
        self.session_count.fetch_sub(1, Ordering::Relaxed);

        if let Entry::Occupied(mut entry) = self.per_ip.entry(ip) {
            if *entry.get() <= 1 {
                entry.remove();
            } else {
                *entry.get_mut() -= 1;
            }
        }
    }

    /// Remove a session only if `condition` still holds at the moment of removal. Checking
    /// beforehand and removing afterwards would delete a session that was refreshed in between.
    fn remove_session_if(&self, session_id: u64, condition: impl Fn(&Session) -> bool) -> bool {
        match self
            .sessions
            .remove_if(&session_id, |_, session| condition(session))
        {
            Some((_, session)) => {
                self.release(session.owner);
                true
            }
            None => false,
        }
    }

    fn handle_register(&self, session_id: u64, source: SocketAddr) {
        let timeout = self.config.session_timeout;

        // An expired session is dead even if the sweep has not removed it yet (Data already
        // treats it that way). Start fresh instead of reviving its stale peers.
        self.remove_session_if(session_id, |session| session.is_expired(timeout));

        match self.sessions.entry(session_id) {
            Entry::Occupied(mut entry) => {
                let session = entry.get_mut();
                if session.register_peer(source) {
                    session.touch();
                }
            }
            Entry::Vacant(entry) => {
                if !self.admit(source.ip()) {
                    return;
                }
                let mut session = Session::new(source.ip());
                session.register_peer(source);
                session.touch();
                entry.insert(session);
            }
        }
    }

    /// Where a Data packet from `source` should go, refreshing the session if it is valid.
    fn route(&self, session_id: u64, source: SocketAddr) -> Option<SocketAddr> {
        let mut entry = self.sessions.get_mut(&session_id)?;
        let session = entry.value_mut();

        if session.is_expired(self.config.session_timeout) {
            return None;
        }

        if session.peer_a != Some(source) && session.peer_b != Some(source) {
            return None;
        }

        session.touch();
        session.destination_for(source)
    }

    fn handle_close(&self, session_id: u64, source: SocketAddr) {
        let now_empty = {
            let Some(mut entry) = self.sessions.get_mut(&session_id) else {
                return;
            };
            let session = entry.value_mut();

            if session.peer_a != Some(source) && session.peer_b != Some(source) {
                return;
            }

            session.remove_peer(source);
            session.is_empty()
        };

        if now_empty {
            self.remove_session_if(session_id, |session| session.is_empty());
        }
    }

    fn expired_ids(&self) -> Vec<u64> {
        let timeout = self.config.session_timeout;
        self.sessions
            .iter()
            .filter(|entry| entry.value().is_expired(timeout))
            .map(|entry| *entry.key())
            .collect()
    }

    fn sweep(&self) {
        self.sweep_with(|| {});
    }

    /// `between` runs after the scan and before the removals; tests use it to refresh a session
    /// in exactly that window.
    fn sweep_with(&self, between: impl FnOnce()) {
        let timeout = self.config.session_timeout;
        let expired = self.expired_ids();

        between();

        for session_id in expired {
            self.remove_session_if(session_id, |session| session.is_expired(timeout));
        }

        // A hash table keeps its capacity after a burst of sessions; give it back.
        let capacity = self.sessions.capacity();
        if capacity > 4096 && self.session_count.load(Ordering::Relaxed) < capacity / 4 {
            self.sessions.shrink_to_fit();
        }
    }

    fn report(&self) {
        let global = self.stats.refused_global.swap(0, Ordering::Relaxed);
        let per_ip = self.stats.refused_per_ip.swap(0, Ordering::Relaxed);
        let oversized = self.stats.oversized.swap(0, Ordering::Relaxed);
        let errors = self.stats.recv_errors.swap(0, Ordering::Relaxed);

        if global + per_ip + oversized + errors > 0 {
            eprintln!(
                "foxpunch: since the last sweep: {global} registrations refused (session limit), \
                 {per_ip} refused (per-address limit), {oversized} oversized packets dropped, \
                 {errors} receive errors"
            );
        }
    }
}

pub struct RelayServer {
    socket: Arc<UdpSocket>,
    shared: Arc<Shared>,
}

impl RelayServer {
    pub fn new(socket: UdpSocket) -> Self {
        Self::with_config(socket, RelayConfig::default())
    }

    pub fn with_config(socket: UdpSocket, config: RelayConfig) -> Self {
        Self {
            socket: Arc::new(socket),
            shared: Arc::new(Shared::new(config)),
        }
    }

    pub async fn bind(address: SocketAddr, config: RelayConfig) -> io::Result<Self> {
        Ok(Self::with_config(UdpSocket::bind(address).await?, config))
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    pub async fn run(self) -> io::Result<()> {
        let sweeper = Arc::clone(&self.shared);

        tokio::spawn(async move {
            let mut interval = time::interval(sweeper.config.cleanup_interval);

            loop {
                interval.tick().await;
                sweeper.sweep();
                sweeper.report();
            }
        });

        // One byte more than the maximum, so an oversized datagram can be told apart from one
        // that fits exactly instead of being silently cut to size.
        let mut buffer = vec![0u8; MAX_PACKET_SIZE + 1];
        let mut consecutive_errors = 0u32;

        loop {
            let (amount, source) = match self.socket.recv_from(&mut buffer).await {
                Ok(received) => {
                    consecutive_errors = 0;
                    received
                }
                Err(error) => {
                    // Windows reports an earlier ICMP "port unreachable" (a peer that went
                    // away) as a connection reset on the next receive. It says nothing about
                    // this datagram and must not stop the relay.
                    if error.kind() == io::ErrorKind::ConnectionReset {
                        continue;
                    }

                    self.shared
                        .stats
                        .recv_errors
                        .fetch_add(1, Ordering::Relaxed);
                    consecutive_errors += 1;
                    if consecutive_errors >= MAX_CONSECUTIVE_RECV_ERRORS {
                        return Err(error);
                    }
                    time::sleep(Duration::from_millis(10)).await;
                    continue;
                }
            };

            if amount > MAX_PACKET_SIZE {
                self.shared.stats.oversized.fetch_add(1, Ordering::Relaxed);
                continue;
            }

            let Some(packet) = parse_packet(&buffer[..amount]) else {
                continue;
            };

            match packet.packet_type {
                PacketType::Register => {
                    self.shared.handle_register(packet.session_id, source);
                }

                PacketType::Data => {
                    if let Some(destination) = self.shared.route(packet.session_id, source) {
                        let _ = self.socket.send_to(&buffer[..amount], destination).await;
                    }
                }

                PacketType::Close => {
                    self.shared.handle_close(packet.session_id, source);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(ip: u8, port: u16) -> SocketAddr {
        SocketAddr::from(([10, 0, 0, ip], port))
    }

    fn shared(max_sessions: usize, max_per_ip: usize, timeout_ms: u64) -> Shared {
        Shared::new(RelayConfig {
            session_timeout: Duration::from_millis(timeout_ms),
            cleanup_interval: Duration::from_secs(3600),
            max_sessions,
            max_sessions_per_ip: max_per_ip,
        })
    }

    fn wait(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    #[test]
    fn two_peers_register_and_route_to_each_other() {
        let s = shared(0, 0, 60_000);
        s.handle_register(1, addr(1, 1000));
        s.handle_register(1, addr(2, 2000));
        assert_eq!(s.route(1, addr(1, 1000)), Some(addr(2, 2000)));
        assert_eq!(s.route(1, addr(2, 2000)), Some(addr(1, 1000)));
        assert_eq!(s.route(1, addr(3, 3000)), None, "a stranger is not routed");
        assert_eq!(
            s.route(2, addr(1, 1000)),
            None,
            "an unknown session is not routed"
        );
    }

    #[test]
    fn the_session_limit_refuses_new_sessions_but_not_existing_ones() {
        let s = shared(2, 0, 60_000);
        s.handle_register(1, addr(1, 1000));
        s.handle_register(2, addr(1, 1001));
        s.handle_register(3, addr(1, 1002));
        assert!(s.sessions.contains_key(&1) && s.sessions.contains_key(&2));
        assert!(
            !s.sessions.contains_key(&3),
            "a session beyond the limit was created"
        );
        assert_eq!(s.session_count.load(Ordering::Relaxed), 2);
        assert_eq!(s.stats.refused_global.load(Ordering::Relaxed), 1);

        s.handle_register(1, addr(2, 2000)); // an existing session can still be joined
        assert_eq!(s.route(1, addr(1, 1000)), Some(addr(2, 2000)));
    }

    #[test]
    fn the_per_address_limit_counts_addresses_not_ports() {
        let s = shared(0, 2, 60_000);
        s.handle_register(1, addr(1, 1000));
        s.handle_register(2, addr(1, 1001)); // same IP, other port
        s.handle_register(3, addr(1, 1002));
        assert!(
            !s.sessions.contains_key(&3),
            "a third session from one IP was created"
        );
        s.handle_register(3, addr(2, 1000)); // a different IP is unaffected
        assert!(s.sessions.contains_key(&3));
        assert_eq!(s.stats.refused_per_ip.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn zero_means_unlimited() {
        let s = shared(0, 0, 60_000);
        for id in 0..500 {
            s.handle_register(id, addr(1, 1000));
        }
        assert_eq!(s.session_count.load(Ordering::Relaxed), 500);
    }

    #[test]
    fn closing_a_session_frees_its_place() {
        let s = shared(1, 1, 60_000);
        s.handle_register(1, addr(1, 1000));
        s.handle_register(2, addr(1, 1000));
        assert!(!s.sessions.contains_key(&2));
        s.handle_close(1, addr(1, 1000));
        assert!(!s.sessions.contains_key(&1));
        s.handle_register(2, addr(1, 1000));
        assert!(s.sessions.contains_key(&2));
    }

    #[test]
    fn a_session_with_one_peer_left_stays_until_the_last_one_closes() {
        let s = shared(0, 0, 60_000);
        s.handle_register(1, addr(1, 1000));
        s.handle_register(1, addr(2, 2000));
        s.handle_close(1, addr(3, 3000)); // not a peer
        s.handle_close(1, addr(1, 1000));
        assert!(s.sessions.contains_key(&1));
        s.handle_close(1, addr(2, 2000));
        assert!(!s.sessions.contains_key(&1));
    }

    #[test]
    fn sweeping_frees_expired_sessions_and_keeps_live_ones() {
        let s = shared(0, 0, 100);
        s.handle_register(1, addr(1, 1000));
        wait(150);
        s.handle_register(2, addr(1, 1001));
        s.sweep();
        assert!(!s.sessions.contains_key(&1));
        assert!(s.sessions.contains_key(&2));
        assert_eq!(s.session_count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_session_refreshed_after_the_scan_is_not_removed() {
        let s = shared(0, 0, 100);
        s.handle_register(1, addr(1, 1000));
        s.handle_register(1, addr(2, 2000));
        wait(150); // expired at the time of the scan

        // The peer sends data in the window between the scan and the removal.
        s.sweep_with(|| {
            s.sessions.get_mut(&1).unwrap().touch();
        });

        assert!(s.sessions.contains_key(&1), "a live session was swept away");
        assert_eq!(s.route(1, addr(1, 1000)), Some(addr(2, 2000)));
    }

    #[test]
    fn registering_into_an_expired_session_starts_a_fresh_one() {
        let s = shared(0, 0, 100);
        s.handle_register(1, addr(1, 1000));
        s.handle_register(1, addr(2, 2000));
        wait(150); // both peers idle: expired, but not swept yet

        s.handle_register(1, addr(1, 1000));
        s.handle_register(1, addr(3, 3000)); // the second peer comes back from a new address

        assert_eq!(s.route(1, addr(1, 1000)), Some(addr(3, 3000)));
        assert_eq!(
            s.route(1, addr(2, 2000)),
            None,
            "a stale peer survived the expiry"
        );
    }

    #[test]
    fn accounting_returns_to_zero() {
        let s = shared(10, 10, 100);
        for id in 0..6 {
            s.handle_register(id, addr(1, 1000));
            s.handle_register(id + 100, addr(2, 1000));
        }
        s.handle_close(0, addr(1, 1000));
        wait(150);
        s.sweep();
        assert_eq!(s.session_count.load(Ordering::Relaxed), 0);
        assert!(s.per_ip.is_empty(), "per-address counters were left behind");
        assert!(s.sessions.is_empty());
    }

    #[test]
    fn memory_is_given_back_after_a_burst_of_sessions() {
        let s = shared(0, 0, 60);
        for id in 0..20_000 {
            s.handle_register(id, addr(1, 1000));
        }
        let during = s.sessions.capacity();
        wait(120); // all of them expire
        s.sweep();
        assert_eq!(s.session_count.load(Ordering::Relaxed), 0);
        assert!(
            s.sessions.capacity() < during / 2,
            "the table kept its burst-time capacity: {} of {during}",
            s.sessions.capacity()
        );
    }

    #[test]
    fn counters_stay_exact_when_the_cap_is_hit_repeatedly() {
        let s = shared(3, 0, 60_000);
        for id in 0..50 {
            s.handle_register(id, addr(1, 1000));
        }
        assert_eq!(s.session_count.load(Ordering::Relaxed), 3);
        assert_eq!(s.sessions.len(), 3);
        assert_eq!(*s.per_ip.get(&IpAddr::from([10, 0, 0, 1])).unwrap(), 3);
    }
}
