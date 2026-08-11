# foxpunch

**Stateless UDP relay for NAT hole-punching — proof of concept.**

Routes UDP packets between two peers behind NAT by session ID, without decrypting or inspecting payloads. Designed as the foundation for a Tailscale/WireGuard-style peer-to-peer tunnel: the relay only exists to help two peers exchange public endpoints and bridge traffic until (or unless) direct hole-punching succeeds.

> **Status: proof of concept.** This implements the core stateless routing loop only. It does not yet include the encryption/PAKE handshake, active hole-punch probing, or the performance work (batched syscalls, CPU-pinned workers) from the original design — see [Roadmap](#roadmap).

## Wire format

Fixed 53-byte header, sized correctly for XChaCha20-Poly1305 (24-byte nonce + 16-byte Poly1305 tag — a full AEAD tag, not a truncated one):

| Field | Size |
|---|---|
| Magic (`FOX9`) | 4 bytes |
| Packet Type | 1 byte |
| Session ID | 8 bytes |
| Nonce | 24 bytes |
| Auth Tag | 16 bytes |
| **Total** | **53 bytes** |

Payload encryption itself isn't wired up yet in this POC — the header is sized to fit it once it is.

## How routing works

- The **first** packet the relay sees for a given session ID registers the sender as `peer_a` and is not forwarded (there's no one to forward it to yet).
- The **next** packet from a *different* address registers as `peer_b` and is immediately forwarded to `peer_a`.
- From then on, packets from either registered peer are forwarded to the other.
- Packets from any third address on an already-established session are silently ignored — verified this actually prevents session injection, not just assumed it.
- Malformed packets (wrong magic bytes, too short) are dropped without disrupting the session or crashing the relay.

All of the above is verified against a real running instance with actual UDP sockets, not just read from the source — see [Testing](#testing).

## Usage

```bash
cargo build --release
./target/release/foxpunch
```

Listens on `0.0.0.0:8080` (currently hardcoded — see Roadmap).

## Testing

```bash
cargo build --release
./target/release/foxpunch &
python3 test_relay.py   # not included in this repo yet; see Roadmap
```

Verified behaviors: registration doesn't forward, bidirectional forwarding once both peers are known, third-party injection into an established session is rejected, and the relay survives malformed packets without disruption.

## Roadmap

- [ ] SPAKE2 + ephemeral X25519 handshake, XChaCha20-Poly1305 payload encryption (the header is already sized for this)
- [ ] Active hole-punch probing so peers can drop the relay once a direct path is confirmed
- [ ] Configurable bind address/port
- [ ] Per-packet concurrency (the routing loop is currently fully serial — see the lock-scoping comment in `main.rs` for why this is safe today and what needs care when concurrency is added)
- [ ] `recvmmsg`/`sendmmsg` batched I/O, CPU-pinned workers

## License

MIT
