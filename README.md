# foxpunch

**Stateless UDP relay for NAT hole-punching — proof of concept.**

Routes UDP packets between two peers behind NAT using a session ID, without decrypting or inspecting the payload. Designed as the foundation for a Tailscale/WireGuard-style peer-to-peer tunnel: the relay helps peers exchange traffic while a direct path is established, and can eventually be bypassed once hole-punching succeeds.

> **Status: proof of concept.** The core relay, session management, packet validation, configurable listening address, and session expiration are implemented. The encryption/PAKE handshake, active hole-punch probing, and high-performance batched I/O are still planned.

## Features

* UDP relay based on a 64-bit session ID
* Two-peer session routing
* Third-party session injection protection
* Malformed packet rejection
* Configurable UDP bind address
* Automatic session expiration
* Fixed 53-byte protocol header
* No payload decryption or inspection by the relay
* Async I/O using Tokio
* Concurrent session storage using DashMap
* Integration testing with real UDP sockets

## Wire format

Each valid packet begins with a fixed **53-byte header**:

| Field          |         Size |
| -------------- | -----------: |
| Magic (`FOX9`) |      4 bytes |
| Packet Type    |       1 byte |
| Session ID     |      8 bytes |
| Nonce          |     24 bytes |
| Auth Tag       |     16 bytes |
| **Total**      | **53 bytes** |

The 24-byte nonce and 16-byte authentication tag correspond to the requirements of **XChaCha20-Poly1305**.

Payload encryption is **not implemented yet**. The header is structured to accommodate the eventual encrypted protocol.

### Byte layout

```text
0                   4 5                 13                37                53
┌───────────────────┬─┬─────────────────┬─────────────────┬─────────────────┐
│    Magic FOX9     │T│   Session ID    │      Nonce      │    Auth Tag     │
│      4 bytes      │1│     8 bytes     │    24 bytes     │    16 bytes     │
└───────────────────┴─┴─────────────────┴─────────────────┴─────────────────┘
                                                        Header = 53 bytes
```

## Routing model

Each session is identified by a 64-bit session ID.

### 1. First peer

The first valid packet received for a new session registers its source address as `peer_a`.

The packet is **not forwarded**, because no second peer is known yet.

```text
Peer A ────────► Relay
                  │
                  └── peer_a = A
```

### 2. Second peer

When a packet arrives from a different address using the same session ID, that address becomes `peer_b`.

The packet is **not forwarded**: only `Data` packets are ever relayed. Both peers then send `Data` to the relay, which passes it to the other one.

```text
Peer A ────────► Relay
                  │
                  └── peer_a = A

Peer B ────────► Relay
                  │
                  └── peer_b = B
```

### 3. Established session

Once both peers are registered, packets are forwarded between them.

```text
Peer A ◄────────► Relay ◄────────► Peer B
```

The relay does not need to understand the application payload.

### 4. Third-party packets

A third address attempting to use an established session is rejected.

```text
Peer C ────────► Relay
                  │
                  └── ignored
```

This prevents an arbitrary third party from injecting packets into an existing two-peer session simply by knowing its session ID.

## Session expiration

Sessions are temporary.

Inactive sessions expire after the configured session timeout, allowing their entries to be removed and preventing the session table from growing indefinitely.

The default timeout is 60 seconds; change it with `--session-timeout <SECONDS>`. A session that has gone idle is treated as gone even before the periodic sweep removes it, so peers that reconnect after an idle period start a fresh session rather than reviving the old one with its stale addresses.

The settings are printed at startup.

```text
FOX9 Relay
Listening on 0.0.0.0:8080
Session timeout: <N> seconds
Session limit: <N>
Sessions per address: <N>
```

---

## Resource limits

Every `Register` packet with a new session ID creates a session, and a session costs about **108 bytes** of memory (measured). Without limits, one ordinary address sending a few hundred thousand 53-byte packets per second could grow the table by hundreds of megabytes within the 60-second timeout.

* `--max-sessions <N>` (default 100000, about 11 MB): once the table is full, `Register` packets for new sessions are ignored. Existing sessions keep working.
* `--max-sessions-per-ip <N>` (default 128): one source IP address cannot create more than this many sessions.
* `0` disables a limit.

The limits bound memory; they do not make the relay immune to a denial of service. While the table is full of someone else's sessions, new sessions are refused until those expire. UDP source addresses can be forged, which defeats the per-address limit; closing that gap needs the relay to validate source addresses before creating a session, which is a protocol change (see the roadmap). Refusals are counted and reported on stderr at each sweep.

Packets larger than 2048 bytes are dropped, not forwarded truncated.

## Usage

### Build

```bash
cargo build --release
```

The resulting binary is:

```text
target/release/foxpunch
```

### Run with the default address

```bash
./target/release/foxpunch
```

The default listening address is:

```text
0.0.0.0:8080
```

### Specify a different address

Use `--listen` to configure the UDP bind address:

```bash
./target/release/foxpunch --listen 0.0.0.0:9000
```

For a specific interface:

```bash
./target/release/foxpunch --listen 192.168.1.10:8080
```

IPv6 addresses can also be supplied when supported by the host:

```bash
./target/release/foxpunch --listen '[::]:8080'
```

### Help

```bash
./target/release/foxpunch --help
```

Example:

```text
Usage:
  ./target/release/foxpunch [OPTIONS]

Options:
  --listen <ADDRESS>            UDP bind address (default: 0.0.0.0:8080)
  --max-sessions <N>            Most sessions held at once, 0 = unlimited (default: 100000)
  --max-sessions-per-ip <N>     Most sessions one IP address may create, 0 = unlimited (default: 128)
  --session-timeout <SECONDS>   Idle time before a session is dropped (default: 60)
  -h, --help                    Show this help
```

## Testing

```bash
cargo test
```

This runs the unit tests and the end-to-end tests in `tests/relay.rs`, which start a relay on an ephemeral port and talk to it over real UDP sockets. They cover forwarding, third-party injection, `Close` handling, malformed and oversized packets, the session and per-address limits, expiry and the sweep, and a peer that disappears mid-session.

Two tests named `known_limitation_*` pin behaviour that cannot be fixed without authentication: a peer that changes address cannot rejoin a live session, and whoever registers second gets the second slot. They exist so that changing this is a deliberate decision.

`tests/test_relay.py` is a manual smoke test against an already running relay. It exits non-zero if any check fails:

```bash
cargo build --release
./target/release/foxpunch --listen 127.0.0.1:8080 &
python3 tests/test_relay.py        # or: python3 tests/test_relay.py <PORT>
```

---

## Architecture

The implementation is separated into protocol, session, and relay components:

```text
src/
├── main.rs
├── lib.rs
├── protocol.rs
├── relay.rs
└── session.rs
tests/
├── relay.rs
└── test_relay.py
```

### `main.rs`

Responsible for:

* Command-line argument parsing (bind address, limits, timeout)
* Server startup

### `lib.rs`

Exposes `RelayServer` and `RelayConfig` so the relay can be started, and tested, on any address.

### `protocol.rs`

Responsible for:

* FOX9 packet format
* Header parsing
* Packet validation
* Fixed header layout

### `session.rs`

Responsible for:

* Peer registration
* Session state and owner address
* Session expiration

### `relay.rs`

Responsible for:

* Receiving UDP packets (and surviving receive errors)
* Looking up sessions
* Session and per-address limits
* Determining the destination peer
* Forwarding packets
* Sweeping expired sessions

## Design goals

foxpunch is intentionally designed around a small relay responsibility.

The relay should eventually know only enough to:

1. Identify the protocol.
2. Identify the session.
3. Authenticate/validate the packet metadata.
4. Determine the other peer.
5. Forward the packet.

It should **not** need to decrypt application data.

The intended architecture is:

```text
                 ┌──────────────────┐
                 │   FOX9 Relay     │
                 │                  │
                 │ Session routing  │
                 │ Packet forwarding│
                 └────────┬─────────┘
                          │
              ┌───────────┴───────────┐
              │                       │
           Peer A                   Peer B
          behind NAT               behind NAT
              │                       │
              └──── direct P2P ───────┘
                    (eventually)
```

The relay therefore acts primarily as a fallback/bootstrap mechanism rather than the permanent data path.

## Current limitations

This is still a proof of concept.

### Encryption

The protocol header has space for an XChaCha20-Poly1305 nonce and authentication tag, but payload encryption is not implemented yet.

### Authentication

The current relay uses session IDs and source addresses for routing. It does not yet implement cryptographic peer authentication.

### NAT traversal

The relay currently forwards packets but does not actively coordinate or probe NAT mappings.

### Direct peer-to-peer fallback

Peers cannot yet automatically determine that a direct path is available and stop using the relay.

### Performance

The current implementation uses a straightforward asynchronous receive/forward loop.

It does not yet implement:

* `recvmmsg`
* `sendmmsg`
* Batched packet processing
* CPU-pinned workers
* Multi-worker packet routing

These are deliberately deferred until the protocol and session semantics are stable.

## Security considerations

The current implementation should **not** be considered production-ready.

In particular:

* Session IDs are not currently cryptographically authenticated.
* The relay does not provide end-to-end encryption yet.
* Session IDs should eventually be unpredictable and authenticated.
* Packet rate is not limited. Session counts are capped (see Resource limits), but a flood can still fill the table and block new sessions until it expires.
* There is currently no authentication/authorization layer for creating sessions.

The third-party source-address check prevents a basic established-session injection scenario, but it is **not a substitute for cryptographic authentication**. Concretely, as tested against this relay:

* **Whoever knows a session ID and registers before the second legitimate peer takes that peer's place.** That attacker receives the first peer's traffic and can answer as the second; the real second peer is silently ignored.
* **A peer whose address changes (for example a NAT rebinding) cannot rejoin a live session.** The relay cannot tell it from an attacker, so the old address stays until the session expires.
* **Forged source addresses defeat the address check.** An attacker who knows the session ID and a peer's address can inject `Data` or end the session. Without knowing any session, an attacker can register a victim's forged address as the second peer and have the relay deliver the attacker's own packets to the victim. This is reflection, not amplification: the bytes out never exceed the bytes in.

The unused 40 header bytes (a 24-byte nonce and a 16-byte tag) are where authentication is meant to go.

## Roadmap

### Protocol and cryptography

* [ ] SPAKE2-based authentication/PAKE
* [ ] Ephemeral X25519 key exchange
* [ ] XChaCha20-Poly1305 payload encryption
* [ ] Cryptographic packet authentication
* [ ] Replay protection
* [ ] Secure session ID generation

### NAT traversal

* [ ] Public endpoint discovery
* [ ] Active UDP hole-punch probing
* [ ] Direct-path detection
* [ ] Automatic relay fallback
* [ ] Relay shutdown after successful P2P establishment

### Relay

* [x] UDP packet reception
* [x] Session-based routing
* [x] Two-peer session model
* [x] Third-party injection rejection
* [x] Malformed packet rejection
* [x] Configurable bind address/port
* [x] Session expiration
* [ ] Rate limiting
* [x] Session and per-address limits
* [ ] Source-address validation before a session is created
* [ ] Improved session lifecycle management

### Performance

* [ ] Per-packet concurrency
* [ ] `recvmmsg`/`sendmmsg`
* [ ] Batched I/O
* [ ] CPU-pinned workers
* [ ] Performance benchmarks
* [ ] High-throughput load testing

### Operational tooling

* [ ] Configuration file
* [ ] Structured logging
* [ ] Metrics
* [ ] Health/status endpoint
* [ ] Graceful shutdown
* [ ] systemd service
* [ ] Container image

## Project status

**Current version:** `0.2.0`

**Stage:** Proof of concept

The current release establishes the basic FOX9 relay and session-routing architecture. The next major development phase is cryptographic protocol design and NAT traversal rather than additional relay functionality.

## License

MIT
