# foxpunch

**UDP relay for NAT hole-punching — proof of concept.**

FoxPunch is a lightweight UDP relay designed to help two peers behind NAT establish communication using a shared session ID. The relay forwards packets between the two registered peers without decrypting or inspecting their payloads.

It is intended as a foundation for a Tailscale/WireGuard-style peer-to-peer tunnel, where the relay can assist with endpoint discovery and traffic forwarding until direct peer-to-peer connectivity is established.

> **Status: proof of concept.** The current implementation provides the core FOX9 packet parsing, session tracking, peer registration, and UDP relay logic. Encryption/PAKE, active hole-punch probing, and high-performance batched I/O are not implemented yet.

## Architecture

The implementation is split into small components:

```text
src/
├── main.rs       # Application entry point and UDP socket setup
├── protocol.rs   # FOX9 packet format and parsing
├── relay.rs      # UDP relay loop
└── session.rs    # Peer/session state
````

The relay currently maintains a mapping between a session ID and two peer addresses:

```text
             ┌─────────────────┐
             │    FoxPunch     │
             │   UDP Relay     │
             └────────┬────────┘
                      │
              session ID = N
                 ┌────┴────┐
                 │         │
              peer A     peer B
              NAT A      NAT B
```

The relay does not currently perform encryption or payload inspection.

## Wire format

Every FOX9 packet begins with a fixed **53-byte header**:

| Field          |         Size |
| -------------- | -----------: |
| Magic (`FOX9`) |      4 bytes |
| Packet Type    |       1 byte |
| Session ID     |      8 bytes |
| Nonce          |     24 bytes |
| Auth Tag       |     16 bytes |
| **Total**      | **53 bytes** |

The 24-byte nonce and 16-byte authentication tag are sized for the planned **XChaCha20-Poly1305** payload encryption.

Encryption is **not implemented yet**. At the current stage, these fields are reserved as part of the protocol layout.

The session ID is encoded as a big-endian `u64`.

## Routing

For each session ID, the relay maintains at most two registered peers.

### 1. First peer

The first valid packet received for a new session registers its source address as `peer_a`.

The packet is not forwarded because no second peer is known yet.

### 2. Second peer

When a packet arrives from a different address using the same session ID, that address becomes `peer_b`.

The packet is immediately forwarded to `peer_a`.

### 3. Established session

Once both peers are registered:

```text
peer_a ──────► relay ──────► peer_b
peer_b ──────► relay ──────► peer_a
```

Packets from either registered peer are forwarded to the other.

### 4. Third-party packets

A packet from an address that is neither `peer_a` nor `peer_b` is silently ignored.

This prevents an unrelated host from injecting packets into an established session simply by knowing its session ID.

### 5. Malformed packets

Packets are discarded when:

* they are shorter than the 53-byte header;
* their magic bytes are not `FOX9`.

Malformed packets do not terminate the relay loop or disturb existing sessions.

## Concurrency and locking

The current relay loop is intentionally serial.

Session state is accessed through `DashMap`, but the map entry guard is explicitly dropped before the asynchronous `send_to()` operation.

This is important because a `DashMap` entry guard holds an internal shard lock. Holding that guard across an `.await` would become problematic once packet processing is made concurrent.

The current flow is therefore:

```text
receive packet
      │
      ▼
parse packet
      │
      ▼
update session state
      │
      ▼
determine destination
      │
      ▼
release DashMap guard
      │
      ▼
await UDP send
```

Per-packet concurrency can be introduced later, provided this lock-scoping property is preserved.

## Usage

Build the release binary:

```bash
cargo build --release
```

Run the relay:

```bash
./target/release/foxpunch
```

The current implementation listens on:

```text
0.0.0.0:8080
```

The bind address and port are currently hardcoded.

On startup, FoxPunch prints:

```text
FOX9 Relay listening on 0.0.0.0:8080
```

## Testing

The repository includes a Python integration test using real UDP sockets:

```bash
cargo build --release
./target/release/foxpunch
```

In another terminal:

```bash
python3 tests/test_relay.py
```

The test creates multiple UDP peers and verifies:

* first-peer registration is not forwarded;
* the second peer is registered correctly;
* packets are forwarded bidirectionally;
* a third-party peer cannot inject packets into an established session;
* malformed packets are ignored;
* the relay continues operating after malformed traffic.

The test exercises the running relay through actual UDP sockets rather than testing the routing logic only through isolated functions.

## Current limitations

This is still a proof of concept.

The following are intentionally not implemented yet:

* payload encryption;
* authentication;
* PAKE handshake;
* ephemeral X25519 key exchange;
* active NAT hole-punch probing;
* direct-path detection;
* relay fallback/teardown;
* configurable bind address and port;
* session expiration/timeout;
* resource limits;
* rate limiting;
* persistent/session authentication;
* IPv6-specific relay handling;
* concurrent packet workers;
* batched UDP syscalls.

The current session table also has no expiration mechanism, so sessions can remain in memory indefinitely.

## Roadmap

### Protocol and security

* [ ] SPAKE2 or equivalent PAKE handshake
* [ ] Ephemeral X25519 key exchange
* [ ] XChaCha20-Poly1305 payload encryption
* [ ] Packet authentication and replay protection
* [ ] Session expiration and cleanup

### NAT traversal

* [ ] Public endpoint discovery
* [ ] Active hole-punch probing
* [ ] Direct-path confirmation
* [ ] Automatic relay fallback
* [ ] Relay teardown after successful direct connection

### Configuration

* [ ] Configurable bind address
* [ ] Configurable port
* [ ] Configuration file / CLI arguments
* [ ] Runtime limits

### Performance

* [ ] Per-packet concurrency
* [ ] `recvmmsg` / `sendmmsg` batched I/O
* [ ] CPU-pinned workers
* [ ] Performance benchmarks
* [ ] Large-scale session testing

## Project status

Current release:

```text
v0.2.0
```

The `v0.2.0` codebase separates protocol parsing, session management, and relay logic into dedicated Rust modules while retaining the original FOX9 routing behavior.

## License

MIT
