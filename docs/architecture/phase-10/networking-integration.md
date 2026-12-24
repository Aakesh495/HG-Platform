# HG Networking Engine Integration

Implemented as a non-breaking adapter in `engines/hg-mod-engine/src/networking/mod.rs` using `hg_networking::Packet` with `MessageType::Payload` (no wire header or `PROTOCOL_VERSION` changes).

## `HGMN` Compatibility Envelope

- 4-byte magic (`b"HGMN"`) + `u16` version (`1`) + strict JSON (`deny_unknown_fields`).
- Hard payload cap: `32 KiB`; max mod entries: `256`.
- Carries `modApiVersion`, deterministic `modSetDigest` (SHA-256 over sorted required `id@version:digest` entries), and sorted `NetworkModEntry` items.
- Server-authoritative validation (`ModCompatibilityList::validate_client`) rejects:
  - HG Mod API version mismatch.
  - Missing required server mods.
  - Version or package digest mismatch on required mods.
  - Client-required mods absent from the server.

## Security Boundary

Plain TCP/UDP transports in `hg-networking` are **unencrypted** and suitable only for loopback/LAN. Production internet multiplayer requires `--features quinn-quic` TLS 1.3. No custom cryptography is introduced.
