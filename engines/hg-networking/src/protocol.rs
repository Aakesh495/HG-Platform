//! Versioned binary packet framing with strict pre-allocation size validation.
//!
//! ## Wire Layout (Big-Endian, Fixed `24`-byte header)
//! | Offset | Size | Field |
//! |---|---|---|
//! | `0` | `4` | Magic (`b"HGNT"`) |
//! | `4` | `2` | `protocol_version` (`u16`) |
//! | `6` | `1` | `delivery` ([`DeliveryMode`]: `0`=ReliableOrdered, `1`=ReliableUnordered, `2`=Unreliable) |
//! | `7` | `1` | `message_type` ([`MessageType`]) |
//! | `8` | `4` | `sequence` (`u32`) |
//! | `12` | `4` | `ack` (`u32`) |
//! | `16` | `4` | `ack_bits` (`u32`) |
//! | `20` | `4` | `payload_len` (`u32`, validated against `max_packet_bytes` **before** allocation) |
//! | `24` | `N` | Raw payload bytes (`N == payload_len`) |

use serde::{Deserialize, Serialize};

use crate::delivery::DeliveryMode;
use crate::error::{NetworkError, NetworkResult};

/// 4-byte protocol magic header (`"HGNT"` — HG Networking Transport).
pub const PACKET_MAGIC: [u8; 4] = *b"HGNT";
/// Fixed wire header size in bytes.
pub const PACKET_HEADER_BYTES: usize = 24;

/// High-level typed packet category carried inside [`PacketHeader`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum MessageType {
    /// Initial handshake / protocol version exchange.
    Handshake = 1,
    /// Authentication token or challenge-response payload.
    Auth = 2,
    /// Bidirectional keepalive / RTT probe.
    Heartbeat = 3,
    /// Periodic entity/world state snapshot.
    Snapshot = 4,
    /// Incremental state delta update.
    Delta = 5,
    /// Client input frame for authoritative server processing.
    Input = 6,
    /// Networked asset reference notification (`AssetId`).
    AssetRef = 7,
    /// Generic application/game payload.
    Payload = 8,
    /// Explicit graceful disconnect notice.
    Disconnect = 9,
}

impl MessageType {
    /// Parses a wire `u8` tag into a [`MessageType`], rejecting unknown tags.
    pub fn from_wire(raw: u8) -> NetworkResult<Self> {
        match raw {
            1 => Ok(Self::Handshake),
            2 => Ok(Self::Auth),
            3 => Ok(Self::Heartbeat),
            4 => Ok(Self::Snapshot),
            5 => Ok(Self::Delta),
            6 => Ok(Self::Input),
            7 => Ok(Self::AssetRef),
            8 => Ok(Self::Payload),
            9 => Ok(Self::Disconnect),
            other => Err(NetworkError::MalformedPacket(format!(
                "unknown message_type tag {other}"
            ))),
        }
    }
}

/// Validated fixed-size packet header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketHeader {
    /// Wire protocol version.
    pub protocol_version: u16,
    /// Desired delivery semantics.
    pub delivery: DeliveryMode,
    /// Message category.
    pub message_type: MessageType,
    /// Sender sequence number.
    pub sequence: u32,
    /// Latest received remote sequence number acknowledged.
    pub ack: u32,
    /// 32-bit bitfield acknowledging `(ack - 1 - bit)` for `bit in 0..32`.
    pub ack_bits: u32,
    /// Payload length in bytes.
    pub payload_len: u32,
}

/// Complete decoded versioned packet with validated payload bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    /// Packet header.
    pub header: PacketHeader,
    /// Raw message payload.
    pub payload: Vec<u8>,
}

impl Packet {
    /// Constructs a new outgoing packet.
    pub fn new(
        protocol_version: u16,
        delivery: DeliveryMode,
        message_type: MessageType,
        sequence: u32,
        payload: Vec<u8>,
    ) -> Self {
        Self {
            header: PacketHeader {
                protocol_version,
                delivery,
                message_type,
                sequence,
                ack: 0,
                ack_bits: 0,
                payload_len: payload.len() as u32,
            },
            payload,
        }
    }

    /// Encodes this packet into a bounded byte vector after validating `max_packet_bytes`.
    pub fn encode(&self, max_packet_bytes: usize) -> NetworkResult<Vec<u8>> {
        let total = PACKET_HEADER_BYTES.checked_add(self.payload.len()).ok_or(
            NetworkError::PayloadTooLarge {
                size: usize::MAX,
                max_bytes: max_packet_bytes,
            },
        )?;
        if total > max_packet_bytes {
            return Err(NetworkError::PayloadTooLarge {
                size: total,
                max_bytes: max_packet_bytes,
            });
        }
        let payload_len =
            u32::try_from(self.payload.len()).map_err(|_| NetworkError::PayloadTooLarge {
                size: self.payload.len(),
                max_bytes: max_packet_bytes,
            })?;
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&PACKET_MAGIC);
        out.extend_from_slice(&self.header.protocol_version.to_be_bytes());
        out.push(self.header.delivery as u8);
        out.push(self.header.message_type as u8);
        out.extend_from_slice(&self.header.sequence.to_be_bytes());
        out.extend_from_slice(&self.header.ack.to_be_bytes());
        out.extend_from_slice(&self.header.ack_bits.to_be_bytes());
        out.extend_from_slice(&payload_len.to_be_bytes());
        out.extend_from_slice(&self.payload);
        Ok(out)
    }

    /// Decodes a packet header from exactly `PACKET_HEADER_BYTES` bytes, enforcing version
    /// and `max_packet_bytes` **before** any payload allocation occurs.
    pub fn decode_header(
        bytes: &[u8],
        expected_version: u16,
        max_packet_bytes: usize,
    ) -> NetworkResult<PacketHeader> {
        if bytes.len() < PACKET_HEADER_BYTES {
            return Err(NetworkError::MalformedPacket(format!(
                "header truncated ({} < {PACKET_HEADER_BYTES} bytes)",
                bytes.len()
            )));
        }
        if bytes[0..4] != PACKET_MAGIC {
            return Err(NetworkError::MalformedPacket(
                "invalid magic bytes".to_owned(),
            ));
        }
        let protocol_version = u16::from_be_bytes([bytes[4], bytes[5]]);
        if protocol_version != expected_version {
            return Err(NetworkError::VersionMismatch {
                expected: expected_version,
                actual: protocol_version,
            });
        }
        let delivery = DeliveryMode::from_wire(bytes[6])?;
        let message_type = MessageType::from_wire(bytes[7])?;
        let sequence = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let ack = u32::from_be_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        let ack_bits = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let payload_len = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);

        let total = PACKET_HEADER_BYTES
            .checked_add(payload_len as usize)
            .ok_or(NetworkError::PayloadTooLarge {
                size: usize::MAX,
                max_bytes: max_packet_bytes,
            })?;
        if total > max_packet_bytes {
            return Err(NetworkError::PayloadTooLarge {
                size: total,
                max_bytes: max_packet_bytes,
            });
        }

        Ok(PacketHeader {
            protocol_version,
            delivery,
            message_type,
            sequence,
            ack,
            ack_bits,
            payload_len,
        })
    }

    /// Decodes a complete packet from a raw buffer, rejecting trailing bytes, truncation,
    /// wrong magic/version, invalid tags, and oversized payloads.
    pub fn decode(
        bytes: &[u8],
        expected_version: u16,
        max_packet_bytes: usize,
    ) -> NetworkResult<Self> {
        if bytes.len() > max_packet_bytes {
            return Err(NetworkError::PayloadTooLarge {
                size: bytes.len(),
                max_bytes: max_packet_bytes,
            });
        }
        let header = Self::decode_header(bytes, expected_version, max_packet_bytes)?;
        let expected_total = PACKET_HEADER_BYTES + header.payload_len as usize;
        if bytes.len() != expected_total {
            return Err(NetworkError::MalformedPacket(format!(
                "length mismatch (got {} bytes, header declared {expected_total})",
                bytes.len()
            )));
        }
        let payload = bytes[PACKET_HEADER_BYTES..expected_total].to_vec();
        Ok(Self { header, payload })
    }
}

/// Sanitizes untrusted peer strings for safe inclusion in structured logs (strips control chars).
pub fn sanitize_peer_text(input: &str, max_len: usize) -> String {
    input
        .chars()
        .filter(|c| !c.is_control())
        .take(max_len)
        .collect()
}
