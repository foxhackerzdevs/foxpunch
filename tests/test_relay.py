import socket
import struct
import time

RELAY = ("127.0.0.1", 8080)
MAGIC = b"FOX9"

def make_packet(session_id, payload=b""):
    header = MAGIC + bytes([0x02])
    header += struct.pack(">Q", session_id)
    header += b"\x00" * 24
    header += b"\x00" * 16
    assert len(header) == 53
    return header + payload

SESSION_ID = 0x1122334455667788

peer_a = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
peer_a.bind(("127.0.0.1", 0)); peer_a.settimeout(2)
peer_b = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
peer_b.bind(("127.0.0.1", 0)); peer_b.settimeout(2)

peer_a.sendto(make_packet(SESSION_ID, b"HELLO_FROM_A_1"), RELAY)
time.sleep(0.2)
try:
    peer_b.recvfrom(2048)
    print("FAIL: peer_b received registration packet")
except socket.timeout:
    print("OK: registration packet not forwarded")

peer_b.sendto(make_packet(SESSION_ID, b"HELLO_FROM_B_1"), RELAY)
time.sleep(0.2)
try:
    data, _ = peer_a.recvfrom(2048)
    print(f"OK: peer_a received forwarded packet, payload={data[53:]}")
except socket.timeout:
    print("FAIL: peer_a received nothing")

peer_a.sendto(make_packet(SESSION_ID, b"DATA_FROM_A_2"), RELAY)
time.sleep(0.2)
try:
    data, _ = peer_b.recvfrom(2048)
    print(f"OK: peer_b received forwarded packet, payload={data[53:]}")
except socket.timeout:
    print("FAIL: peer_b received nothing")

peer_c = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
peer_c.bind(("127.0.0.1", 0)); peer_c.settimeout(1)
peer_c.sendto(make_packet(SESSION_ID, b"INJECTED"), RELAY)
time.sleep(0.2)
try:
    peer_a.recvfrom(2048)
    print("FAIL: injected packet reached peer_a")
except socket.timeout:
    print("OK: third-party injection correctly ignored")

bad_pkt = b"XXXX" + b"\x00" * 49
peer_a.sendto(bad_pkt, RELAY)
time.sleep(0.2)
peer_a.sendto(make_packet(SESSION_ID, b"STILL_ALIVE"), RELAY)
time.sleep(0.2)
try:
    data, _ = peer_b.recvfrom(2048)
    print(f"OK: relay survived bad-magic packet, payload={data[53:]}")
except socket.timeout:
    print("FAIL: relay stopped responding after bad-magic packet")
