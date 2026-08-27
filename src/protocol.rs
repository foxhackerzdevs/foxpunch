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

#[derive(Debug)]
pub struct Packet<'a> {
    pub packet_type: PacketType,
    pub session_id: u64,
    pub payload: &'a [u8],
}

pub fn parse_packet(data: &[u8]) -> Option<Packet<'_>> {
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
        payload: &data[HEADER_SIZE..],
    })
}
