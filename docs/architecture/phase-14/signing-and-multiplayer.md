# Ed25519 Package Signing & Encrypted QUIC Prototype

## Ed25519 Mod Signing (`engines/hg-mod-engine/src/signing.rs`)

Powered by `ring 0.17.14` (zero new crates.io dependencies):
- **Integrity vs. Authenticity:** SHA-256 checks byte integrity only; Ed25519 authenticates the
  publisher over `HGMOD_SIG_V1\0<mod_id>\0<version>\0<digest>\0<key_id>`.
- Hosts configure `ModEngineConfig::trusted_signing_keys` and `revoked_key_ids`.
- `ModPackage::from_parts_signed` verifies signature fail-closed and allows signed mods even when
  `allow_unsigned_local == false` (default).
- **No private keys** are embedded in the launcher, runtime, or repository.

## Encrypted QUIC Two-Client Prototype (`engines/hg-networking/tests/quic_multiplayer_e2e.rs`)

- Ephemeral RFC 5280 self-signed Ed25519 X.509 v3 DER certificate generated in-memory via `ring`.
- Two clients establish **real TLS 1.3 QUIC encrypted sessions** with an authoritative server
  using `quinn 0.11.12` + `rustls 0.23.47`.
- Valid movement (`+5`) applied authoritatively; invalid teleport (`+9999`) rejected server-side.
- Replicated authoritative snapshot (`5`) verified on both clients over encrypted streams.
- Clean client disconnect confirmed via QUIC `ApplicationClosed`.
