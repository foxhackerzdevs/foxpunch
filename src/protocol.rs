use std::convert::TryInto;

pub const MAGIC: &[u8; 4] = b"FOX9";
pub const HEADER_SIZE: usize = 53;
pub const MAX_PACKET_SIZE: usize = 2048;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketType {
    Register = 0x01,
    Data = 0x02,
    Close = 0x03,
}

impl PacketType {
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            0x01 => Some(Self::Register),
            0x02 => Some(Self::Data),
            0x03 => Some(Self::Close),
            _ => None,
        }
    }
}

/// The part of a packet the relay looks at. The relay forwards the whole datagram, so the
/// payload itself is never inspected.
#[derive(Debug)]
pub struct Packet {
    pub packet_type: PacketType,
    pub session_id: u64,
}

pub fn parse_packet(data: &[u8]) -> Option<Packet> {
    if data.len() < HEADER_SIZE {
        return None;
    }

    if &data[..4] != MAGIC {
        return None;
    }

    let packet_type = PacketType::from_u8(data[4])?;

    let session_id = u64::from_be_bytes(data[5..13].try_into().ok()?);

    Some(Packet {
        packet_type,
        session_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(kind: u8, session_id: u64, payload: &[u8]) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(MAGIC);
        data.push(kind);
        data.extend_from_slice(&session_id.to_be_bytes());
        data.resize(HEADER_SIZE, 0);
        data.extend_from_slice(payload);
        data
    }

    #[test]
    fn parses_every_packet_type() {
        for (byte, expected) in [
            (0x01, PacketType::Register),
            (0x02, PacketType::Data),
            (0x03, PacketType::Close),
        ] {
            let parsed = parse_packet(&packet(byte, 7, b"")).unwrap();
            assert_eq!(parsed.packet_type, expected);
            assert_eq!(parsed.session_id, 7);
        }
    }

    #[test]
    fn session_id_is_big_endian() {
        let parsed = parse_packet(&packet(0x01, 0x1122334455667788, b"")).unwrap();
        assert_eq!(parsed.session_id, 0x1122334455667788);
        let parsed = parse_packet(&packet(0x01, u64::MAX, b"")).unwrap();
        assert_eq!(parsed.session_id, u64::MAX);
    }

    #[test]
    fn a_payload_does_not_change_how_the_header_is_read() {
        let parsed = parse_packet(&packet(0x02, 9, &[0xAB; 1500])).unwrap();
        assert_eq!(
            (parsed.packet_type, parsed.session_id),
            (PacketType::Data, 9)
        );
    }

    #[test]
    fn anything_shorter_than_a_header_is_rejected() {
        let full = packet(0x01, 1, b"");
        for length in 0..HEADER_SIZE {
            assert!(parse_packet(&full[..length]).is_none(), "length {length}");
        }
        assert!(parse_packet(&full).is_some());
    }

    #[test]
    fn wrong_magic_is_rejected() {
        let mut data = packet(0x01, 1, b"");
        for position in 0..4 {
            let original = data[position];
            data[position] ^= 0xFF;
            assert!(parse_packet(&data).is_none(), "magic byte {position}");
            data[position] = original;
        }
    }

    #[test]
    fn unknown_packet_types_are_rejected() {
        for byte in [0x00u8, 0x04, 0x7F, 0xFF] {
            assert!(
                parse_packet(&packet(byte, 1, b"")).is_none(),
                "type {byte:#x}"
            );
        }
    }
}
