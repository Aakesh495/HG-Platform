# HG Networking Engine — Security and Threat Model

## Mandatory Controls

1. **No custom cryptography:** Authentication uses `ring::hmac::HMAC_SHA256` with `subtle::ConstantTimeEq`. Transport encryption uses TLS 1.3 via `quinn` + `rustls` (`ring`).
2. **Pre-allocation size limits:** `Packet::decode_header` rejects oversized `payload_len` before any heap allocation.
3. **Bounded queues and tasks:** All `tokio::sync::mpsc` channels are strictly bounded; `JoinSet` task count is capped at `max_connections + 4`.
4. **Connection and timeout caps:** `ConnectionRegistry` enforces `max_connections` and sweeps expired `Handshaking`/`Authenticating` and idle `Connected` peers.
5. **Secret redaction:** `HmacAuthenticator`'s `Debug` outputs `<redacted>`. `ConnectionSummary` and `NetworkDiagnosticsSnapshot` omit tokens, keys, passwords, and raw payloads.
6. **Log-injection resistance:** `sanitize_peer_text` strips control characters.
7. **Zero `unsafe` code:** `#![forbid(unsafe_code)]` enforced crate-wide.

## Explicit Limitations

- Plain TCP/UDP helpers are **unencrypted** and must not be used directly over untrusted public networks without `--features quinn-quic` (or an external encrypted tunnel).
- No DDoS amplification mitigation/stateless retry token service or NAT hole-punching (STUN/TURN/ICE) is implemented in Phase 9.
- Production PKI/certificate issuance and rotation remain caller/deployment responsibilities; no private keys are stored in the repository.
- Cross-CPU bitwise IEEE-754 determinism is not claimed (inherited from Phase 5 `hg-physics`).
