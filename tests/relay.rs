//! End-to-end tests: real UDP sockets talking to a real relay on an ephemeral port.

use std::net::SocketAddr;
use std::time::Duration;

use foxpunch::{RelayConfig, RelayServer};
use tokio::net::UdpSocket;
use tokio::time::{sleep, timeout};

const REGISTER: u8 = 0x01;
const DATA: u8 = 0x02;
const CLOSE: u8 = 0x03;
const HEADER: usize = 53;
const MAX_PACKET: usize = 2048;

fn packet(kind: u8, session_id: u64, payload: &[u8]) -> Vec<u8> {
    let mut data = b"FOX9".to_vec();
    data.push(kind);
    data.extend_from_slice(&session_id.to_be_bytes());
    data.resize(HEADER, 0);
    data.extend_from_slice(payload);
    data
}

fn config() -> RelayConfig {
    RelayConfig {
        session_timeout: Duration::from_secs(60),
        cleanup_interval: Duration::from_secs(3600),
        max_sessions: 0,
        max_sessions_per_ip: 0,
    }
}

async fn start(config: RelayConfig) -> SocketAddr {
    let server = RelayServer::bind("127.0.0.1:0".parse().unwrap(), config)
        .await
        .unwrap();
    let address = server.local_addr().unwrap();
    tokio::spawn(server.run());
    address
}

async fn peer() -> UdpSocket {
    UdpSocket::bind("127.0.0.1:0").await.unwrap()
}

async fn send(socket: &UdpSocket, relay: SocketAddr, kind: u8, session_id: u64, payload: &[u8]) {
    socket
        .send_to(&packet(kind, session_id, payload), relay)
        .await
        .unwrap();
}

async fn receive(socket: &UdpSocket, wait_ms: u64) -> Option<Vec<u8>> {
    let mut buffer = vec![0u8; 65535];
    match timeout(
        Duration::from_millis(wait_ms),
        socket.recv_from(&mut buffer),
    )
    .await
    {
        Ok(Ok((amount, _))) => Some(buffer[..amount].to_vec()),
        _ => None,
    }
}

async fn settle() {
    sleep(Duration::from_millis(40)).await;
}

/// Two peers registered in one session.
async fn pair(relay: SocketAddr, session_id: u64) -> (UdpSocket, UdpSocket) {
    let (a, b) = (peer().await, peer().await);
    send(&a, relay, REGISTER, session_id, b"").await;
    settle().await;
    send(&b, relay, REGISTER, session_id, b"").await;
    settle().await;
    (a, b)
}

/// True if a Data packet from `from` reaches `to`.
async fn delivers(relay: SocketAddr, session_id: u64, from: &UdpSocket, to: &UdpSocket) -> bool {
    send(from, relay, DATA, session_id, b"probe").await;
    receive(to, 300).await.is_some()
}

#[tokio::test]
async fn data_is_forwarded_unchanged_in_both_directions() {
    let relay = start(config()).await;
    let (a, b) = pair(relay, 1).await;

    send(&a, relay, DATA, 1, b"hello B").await;
    assert_eq!(receive(&b, 500).await.unwrap(), packet(DATA, 1, b"hello B"));
    send(&b, relay, DATA, 1, b"hello A").await;
    assert_eq!(receive(&a, 500).await.unwrap(), packet(DATA, 1, b"hello A"));
}

#[tokio::test]
async fn registration_packets_are_not_forwarded() {
    let relay = start(config()).await;
    let (a, b) = (peer().await, peer().await);
    send(&a, relay, REGISTER, 2, b"").await;
    settle().await;
    send(&b, relay, REGISTER, 2, b"").await;
    assert!(
        receive(&a, 300).await.is_none(),
        "the second registration was forwarded"
    );
    assert!(receive(&b, 100).await.is_none());
}

#[tokio::test]
async fn data_before_the_second_peer_arrives_is_dropped() {
    let relay = start(config()).await;
    let a = peer().await;
    send(&a, relay, REGISTER, 3, b"").await;
    settle().await;
    send(&a, relay, DATA, 3, b"nobody is listening").await;
    let b = peer().await;
    send(&b, relay, REGISTER, 3, b"").await;
    assert!(
        receive(&b, 300).await.is_none(),
        "an early packet was queued and delivered later"
    );
}

#[tokio::test]
async fn a_stranger_cannot_inject_register_or_close() {
    let relay = start(config()).await;
    let (a, b) = pair(relay, 4).await;
    let stranger = peer().await;

    send(&stranger, relay, DATA, 4, b"injected").await;
    assert!(receive(&a, 200).await.is_none());
    assert!(receive(&b, 200).await.is_none());

    send(&stranger, relay, REGISTER, 4, b"").await; // a third peer is refused
    send(&stranger, relay, CLOSE, 4, b"").await; // a non-peer cannot close it
    settle().await;
    assert!(
        delivers(relay, 4, &a, &b).await,
        "the session did not survive a stranger"
    );
    assert!(
        receive(&stranger, 200).await.is_none(),
        "the stranger was given a slot"
    );
}

#[tokio::test]
async fn a_peer_can_close_and_the_session_id_can_be_used_again() {
    let relay = start(config()).await;
    let (a, b) = pair(relay, 5).await;
    send(&a, relay, CLOSE, 5, b"").await;
    settle().await;
    assert!(
        !delivers(relay, 5, &b, &a).await,
        "data flowed after a close"
    );
    send(&b, relay, CLOSE, 5, b"").await;
    settle().await;

    let (c, d) = pair(relay, 5).await;
    assert!(delivers(relay, 5, &c, &d).await);
}

#[tokio::test]
async fn sessions_are_isolated_from_each_other() {
    let relay = start(config()).await;
    let (a1, b1) = pair(relay, 10).await;
    let (a2, b2) = pair(relay, 11).await;
    send(&a1, relay, DATA, 10, b"for B1").await;
    assert!(receive(&b1, 300).await.is_some());
    assert!(receive(&a2, 100).await.is_none());
    assert!(receive(&b2, 100).await.is_none());
}

#[tokio::test]
async fn junk_does_not_disturb_the_relay() {
    let relay = start(config()).await;
    let (a, b) = pair(relay, 6).await;
    let junk = peer().await;

    let mut blobs: Vec<Vec<u8>> = vec![
        vec![],
        vec![0x42],
        b"FOX9".to_vec(),
        [b"NOPE".as_slice(), &[0u8; 60]].concat(),
        packet(0x00, 6, b"unknown type 0"),
        packet(0x04, 6, b"unknown type 4"),
        packet(0xFF, 6, b"unknown type 255"),
    ];
    for length in 0..HEADER {
        blobs.push(packet(DATA, 6, b"")[..length].to_vec());
    }
    for blob in blobs {
        junk.send_to(&blob, relay).await.unwrap();
    }
    settle().await;
    assert!(
        delivers(relay, 6, &a, &b).await,
        "the relay stopped working after junk"
    );
    assert!(receive(&b, 100).await.is_none());
}

#[tokio::test]
async fn a_packet_of_exactly_the_maximum_size_is_forwarded_intact() {
    let relay = start(config()).await;
    let (a, b) = pair(relay, 7).await;
    let payload: Vec<u8> = (0..MAX_PACKET - HEADER).map(|i| (i % 251) as u8).collect();
    send(&a, relay, DATA, 7, &payload).await;
    assert_eq!(receive(&b, 500).await.unwrap(), packet(DATA, 7, &payload));
}

#[tokio::test]
async fn an_oversized_packet_is_dropped_not_delivered_truncated() {
    let relay = start(config()).await;
    let (a, b) = pair(relay, 8).await;
    for extra in [1usize, 2, 952, 4000] {
        let payload = vec![0xAB; MAX_PACKET - HEADER + extra];
        send(&a, relay, DATA, 8, &payload).await;
        assert!(
            receive(&b, 300).await.is_none(),
            "{extra} bytes over the limit were delivered"
        );
    }
    assert!(
        delivers(relay, 8, &a, &b).await,
        "a normal packet no longer works afterwards"
    );
}

#[tokio::test]
async fn the_session_limit_protects_the_relay_without_hurting_existing_users() {
    let relay = start(RelayConfig {
        max_sessions: 3,
        ..config()
    })
    .await;
    let (a, b) = pair(relay, 20).await;
    let _others = (pair(relay, 21).await, pair(relay, 22).await);

    let (c, d) = pair(relay, 23).await; // the fourth session
    assert!(
        !delivers(relay, 23, &c, &d).await,
        "a session beyond the limit worked"
    );

    assert!(
        delivers(relay, 20, &a, &b).await,
        "an existing session was affected"
    );
    assert!(delivers(relay, 20, &b, &a).await);

    send(&a, relay, CLOSE, 20, b"").await;
    send(&b, relay, CLOSE, 20, b"").await;
    settle().await;
    let (e, f) = pair(relay, 24).await; // a place has been freed
    assert!(delivers(relay, 24, &e, &f).await);
}

#[tokio::test]
async fn a_flood_of_fresh_session_ids_cannot_grow_the_table_beyond_the_limit() {
    let relay = start(RelayConfig {
        max_sessions: 50,
        ..config()
    })
    .await;
    let flooder = peer().await;
    for id in 1000..3000u64 {
        send(&flooder, relay, REGISTER, id, b"").await;
    }
    settle().await;
    sleep(Duration::from_millis(200)).await;

    // Count how many of the flood's sessions actually exist: a second peer can only join, and
    // so only receive data, in a session that was created.
    let probe = peer().await;
    let mut created = 0;
    for id in 1000..3000u64 {
        send(&probe, relay, REGISTER, id, b"").await;
    }
    settle().await;
    sleep(Duration::from_millis(200)).await;
    for id in 1000..3000u64 {
        send(&flooder, relay, DATA, id, b"x").await;
    }
    while receive(&probe, 150).await.is_some() {
        created += 1;
    }
    assert!(created <= 50, "{created} sessions exist, the limit is 50");
    assert!(
        created >= 40,
        "far fewer sessions than the limit were created: {created}"
    );
}

#[tokio::test]
async fn the_per_address_limit_stops_one_address_from_using_all_the_places() {
    let relay = start(RelayConfig {
        max_sessions: 100,
        max_sessions_per_ip: 3,
        ..config()
    })
    .await;
    // Every test peer is 127.0.0.1, so they all count as one address.
    let mut working = 0;
    for id in 30..40u64 {
        let (a, b) = pair(relay, id).await;
        if delivers(relay, id, &a, &b).await {
            working += 1;
        }
    }
    assert_eq!(
        working, 3,
        "one address held {working} sessions, the limit is 3"
    );
}

#[tokio::test]
async fn an_idle_session_expires_and_its_place_is_freed() {
    let relay = start(RelayConfig {
        session_timeout: Duration::from_millis(300),
        cleanup_interval: Duration::from_millis(100),
        max_sessions: 1,
        ..config()
    })
    .await;
    let (a, b) = pair(relay, 50).await;
    assert!(delivers(relay, 50, &a, &b).await);

    sleep(Duration::from_millis(700)).await; // idle: expired and swept
    assert!(
        !delivers(relay, 50, &a, &b).await,
        "an expired session still forwards"
    );

    let (c, d) = pair(relay, 51).await; // the single place is free again
    assert!(delivers(relay, 51, &c, &d).await);
}

#[tokio::test]
async fn activity_keeps_a_session_alive_past_the_timeout() {
    let relay = start(RelayConfig {
        session_timeout: Duration::from_millis(400),
        cleanup_interval: Duration::from_millis(100),
        ..config()
    })
    .await;
    let (a, b) = pair(relay, 60).await;
    for _ in 0..8 {
        sleep(Duration::from_millis(150)).await;
        assert!(
            delivers(relay, 60, &a, &b).await,
            "an active session expired"
        );
    }
}

#[tokio::test]
async fn a_peer_that_comes_back_after_expiry_from_a_new_address_can_rejoin() {
    // Not swept (long interval): the session is dead but still in the table.
    let relay = start(RelayConfig {
        session_timeout: Duration::from_millis(300),
        ..config()
    })
    .await;
    let (a, b) = pair(relay, 70).await;
    sleep(Duration::from_millis(450)).await;

    send(&a, relay, REGISTER, 70, b"").await;
    settle().await;
    let b_again = peer().await; // same user, new port (for example a NAT rebinding)
    send(&b_again, relay, REGISTER, 70, b"").await;
    settle().await;
    assert!(
        delivers(relay, 70, &a, &b_again).await,
        "the stale peer from before the expiry came back"
    );
    assert!(!delivers(relay, 70, &a, &b).await);
}

#[tokio::test]
async fn known_limitation_a_peer_that_changes_address_cannot_rejoin_a_live_session() {
    // The relay has no way to tell a peer whose address changed from an attacker, so a full
    // session keeps its two addresses until it expires. This test pins that behaviour: changing
    // it needs authentication first, and should be a deliberate decision.
    let relay = start(config()).await;
    let (a, b) = pair(relay, 80).await;
    let b_rebound = peer().await;
    send(&b_rebound, relay, REGISTER, 80, b"").await;
    settle().await;

    assert!(
        delivers(relay, 80, &a, &b).await,
        "data goes to the old address"
    );
    assert!(
        !delivers(relay, 80, &b_rebound, &a).await,
        "the new address was accepted"
    );
}

#[tokio::test]
async fn known_limitation_whoever_registers_second_gets_the_second_slot() {
    // Without authentication the session id is the only secret: anyone who knows it and gets
    // there before the real second peer receives that peer's traffic.
    let relay = start(config()).await;
    let (alice, mallory, bob) = (peer().await, peer().await, peer().await);
    send(&alice, relay, REGISTER, 90, b"").await;
    settle().await;
    send(&mallory, relay, REGISTER, 90, b"").await;
    settle().await;
    send(&bob, relay, REGISTER, 90, b"").await;
    settle().await;

    assert!(delivers(relay, 90, &alice, &mallory).await);
    assert!(!delivers(relay, 90, &alice, &bob).await);
}

#[tokio::test]
async fn the_relay_keeps_working_after_a_peer_disappears_mid_session() {
    // Sending to a peer whose socket is gone can make the next receive fail on some systems
    // (Windows reports it as a connection reset). The relay must carry on regardless.
    let relay = start(config()).await;
    let (a, b) = pair(relay, 95).await;
    drop(b);
    for _ in 0..5 {
        send(&a, relay, DATA, 95, b"anyone there?").await;
        sleep(Duration::from_millis(30)).await;
    }

    let (c, d) = pair(relay, 96).await;
    assert!(
        delivers(relay, 96, &c, &d).await,
        "the relay stopped working after a peer vanished"
    );
}
