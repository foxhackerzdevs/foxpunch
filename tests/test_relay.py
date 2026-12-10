import socket
import struct
import subprocess
import sys
import time

# Usage: python tests/test_relay.py [PORT]   (a relay must already be listening on 127.0.0.1:PORT)
RELAY = ("127.0.0.1", int(sys.argv[1]) if len(sys.argv) > 1 else 8080)

failures = []


def fail(message):
    print("FAIL: " + message)
    failures.append(message)

MAGIC = b"FOX9"

REGISTER = 0x01
DATA = 0x02
CLOSE = 0x03


def make_packet(session_id, packet_type, payload=b""):
    header = MAGIC + bytes([packet_type])
    header += struct.pack(">Q", session_id)
    header += b"\x00" * 24
    header += b"\x00" * 16

    assert len(header) == 53

    return header + payload


SESSION_ID = 0x1122334455667788


def make_socket():
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind(("127.0.0.1", 0))
    sock.settimeout(2)
    return sock


peer_a = make_socket()
peer_b = make_socket()
peer_c = make_socket()

peer_a.sendto(
    make_packet(SESSION_ID, REGISTER),
    RELAY,
)

time.sleep(0.1)

try:
    peer_b.recvfrom(2048)
    fail("registration packet was forwarded")
except socket.timeout:
    print("OK: registration packet not forwarded")


peer_b.sendto(
    make_packet(SESSION_ID, REGISTER),
    RELAY,
)

time.sleep(0.1)

try:
    peer_a.recvfrom(2048)
    fail("second registration packet was forwarded")
except socket.timeout:
    print("OK: second registration packet not forwarded")


peer_a.sendto(
    make_packet(SESSION_ID, DATA, b"HELLO_FROM_A"),
    RELAY,
)

try:
    data, address = peer_b.recvfrom(2048)

    assert data[53:] == b"HELLO_FROM_A"

    print(
        f"OK: A -> B forwarded, "
        f"payload={data[53:]!r}"
    )
except socket.timeout:
    fail("A -> B forwarding failed")


peer_b.sendto(
    make_packet(SESSION_ID, DATA, b"HELLO_FROM_B"),
    RELAY,
)

try:
    data, address = peer_a.recvfrom(2048)

    assert data[53:] == b"HELLO_FROM_B"

    print(
        f"OK: B -> A forwarded, "
        f"payload={data[53:]!r}"
    )
except socket.timeout:
    fail("B -> A forwarding failed")


peer_c.sendto(
    make_packet(SESSION_ID, DATA, b"INJECTED"),
    RELAY,
)

try:
    peer_a.recvfrom(2048)
    fail("third-party packet reached A")
except socket.timeout:
    print("OK: third-party injection rejected")


bad_packets = [
    b"",
    b"XXXX" + b"\x00" * 49,
    MAGIC + b"\x99" + b"\x00" * 48,
    MAGIC + bytes([DATA]) + b"\x00" * 48,
]

for packet in bad_packets:
    peer_a.sendto(packet, RELAY)

time.sleep(0.1)

peer_a.sendto(
    make_packet(SESSION_ID, DATA, b"STILL_ALIVE"),
    RELAY,
)

try:
    data, _ = peer_b.recvfrom(2048)

    assert data[53:] == b"STILL_ALIVE"

    print("OK: relay survived malformed packets")
except socket.timeout:
    fail("relay stopped responding")


peer_a.sendto(
    make_packet(SESSION_ID, CLOSE),
    RELAY,
)

time.sleep(0.1)

peer_b.sendto(
    make_packet(SESSION_ID, DATA, b"AFTER_CLOSE"),
    RELAY,
)

try:
    peer_a.recvfrom(2048)
    fail("closed session still forwarded data")
except socket.timeout:
    print("OK: CLOSE terminated session")


peer_a.close()
peer_b.close()
peer_c.close()

if failures:
    print(f"{len(failures)} check(s) FAILED")
    sys.exit(1)

print("All relay tests passed.")
