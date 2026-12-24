# HG Networking Engine — Transport Layer and QUIC

## Supported Transports

| Transport | Availability | Guarantees | Security Posture |
|---|---|---|---|
| `MemoryLoopbackTransport` | Default | Deterministic loss, duplicate, and adjacent-swap reorder injection (xorshift64 seeded) | In-process testing/simulation |
| `TcpTransportListener` / `connect_tcp` / `read_tcp_packet` / `write_tcp_packet` | Default (`tokio::net`) | Reliable ordered byte stream, strict pre-allocation header read, timeouts | **Unencrypted** — loopback, LAN, or tunneled use only |
| `UdpEndpoint` | Default (`tokio::net`) | Unreliable low-latency datagrams, strict datagram byte cap, timeouts | **Unencrypted** — loopback, LAN, or tunneled use only |
| `hg_networking::quic` | Feature `--features quinn-quic` (`quinn 0.11` + `rustls 0.23` / `ring`) | TLS 1.3 multiplexed reliable bidirectional streams + unreliable datagrams (RFC 9221), ALPN `hg-net-1` | **Encrypted TLS 1.3** — caller supplies DER cert/key and strict `RootCertStore` |

## QUIC Design Rules

- No private keys, self-signed test certs, or insecure cert-verification bypasses are bundled in the crate.
- `quic::ensure_ring_provider()` idempotently installs `rustls::crypto::ring::default_provider()`.
- `quic::build_client_config(roots)` enforces standard certificate chain verification against `roots`.
- `quic::build_server_config(chain, key, max_bidi)` bounds concurrent bidirectional streams and fails closed on empty/invalid cert material.
- All QUIC reads/writes enforce `timeout` and `max_packet_bytes` before payload allocation.
