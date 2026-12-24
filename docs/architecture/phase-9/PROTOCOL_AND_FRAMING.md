# HG Networking Engine — Protocol and Framing

## Wire Layout (`HGNT` v1, Big-Endian)

Fixed `24`-byte header followed by `payload_len` raw payload bytes:

| Offset | Size | Field | Validation |
|---|---|---|---|
| `0` | `4` | Magic (`b"HGNT"`) | Exact match required |
| `4` | `2` | `protocol_version` (`u16`) | Exact match against `expected_version` |
| `6` | `1` | `delivery` (`u8`) | `0`=ReliableOrdered, `1`=ReliableUnordered, `2`=Unreliable |
| `7` | `1` | `message_type` (`u8`) | `1..=9` (`Handshake`, `Auth`, `Heartbeat`, `Snapshot`, `Delta`, `Input`, `AssetRef`, `Payload`, `Disconnect`) |
| `8` | `4` | `sequence` (`u32`) | Wrap-safe modular sequence number |
| `12` | `4` | `ack` (`u32`) | Latest remote sequence acknowledged |
| `16` | `4` | `ack_bits` (`u32`) | Bitfield acknowledging `(ack - 1 - bit)` for `bit in 0..32` |
| `20` | `4` | `payload_len` (`u32`) | Checked against `max_packet_bytes` **before** allocation |

## Defensive Guarantees

- `Packet::decode_header` checks `magic`, `protocol_version`, `delivery`, `message_type`, and `PACKET_HEADER_BYTES + payload_len <= max_packet_bytes` (with checked addition) **before** allocating any payload buffer.
- `Packet::decode` rejects truncated headers, oversized raw buffers, and trailing bytes.
- Default `max_packet_bytes` is `64 KiB`; hard maximum is `1 MiB`.
- `sanitize_peer_text` strips ASCII control characters (including `\r`, `\n`, `\0`) to prevent log injection.

## Delivery Semantics

- `DuplicateWindow`: bounded sliding ring (`32..=1024`) with wrap-safe signed modular delta.
- `AckTracker`: bounded in-flight timestamp map, 32-bit ACK bitfield, EWMA RTT (`0.875/0.125`), expiration sweep for packet-loss ratio.
- `RetryPolicy`: bounded exponential backoff capped by `max_delay` and `max_attempts`.
