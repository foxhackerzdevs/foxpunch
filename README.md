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

The packet is immediately forwarded to `peer_a`.

```text
Peer A ────────► Relay
                  │
                  └── peer_a = A

Peer B ────────► Relay ────────► Peer A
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

The current timeout is exposed by the server at startup.

```text
FOX9 Relay
Listening on 0.0.0.0:8080
Session timeout: <N> seconds
```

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
  ./target/release/foxpunch [--listen <ADDRESS>]

Options:
  --listen <ADDRESS>   UDP bind address (default: 0.0.0.0:8080)
  -h, --help            Show this help
```

## Testing

The repository contains an integration-style Python test that communicates with a running relay using actual UDP sockets.

Start the relay:

```bash
cargo build --release
./target/release/foxpunch &
```

Then run:

```bash
python3 tests/test_relay.py
```

The test verifies:

* First-peer registration does not forward the packet
* Second-peer registration is forwarded to the first peer
* Established sessions forward packets bidirectionally
* Third-party injection is rejected
* Invalid magic bytes are rejected
* Malformed packets do not crash the relay
* The established session continues working after malformed traffic
* Session behavior works through real UDP sockets rather than mocked interfaces

## Architecture

The implementation is separated into protocol, session, and relay components:

```text
src/
├── main.rs
├── protocol.rs
├── relay.rs
└── session.rs
```

### `main.rs`

Responsible for:

* Command-line argument parsing
* Configurable bind address
* UDP socket creation
* Server startup

### `protocol.rs`

Responsible for:

* FOX9 packet format
* Header parsing
* Packet validation
* Fixed header layout

### `session.rs`

Responsible for:

* Peer registration
* Session state
* Session expiration
* Session timeout handling

### `relay.rs`

Responsible for:

* Receiving UDP packets
* Looking up sessions
* Determining the destination peer
* Forwarding packets
* Maintaining the relay loop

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
* Rate limiting is not yet implemented.
* Resource-exhaustion protections need further work.
* There is currently no authentication/authorization layer for creating sessions.

The third-party source-address check prevents a basic established-session injection scenario, but it is **not a substitute for cryptographic authentication**.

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
* [ ] Resource limits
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
