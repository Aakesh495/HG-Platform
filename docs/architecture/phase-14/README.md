# Phase 14 — Native Runtime Integration & Playable Vertical Slice

Phase 14 connects HG Platform's engines into a working live native runtime session coordinated by
`HostOrchestrator` inside `runtimes/hg-native-bin`, verified over authenticated Windows Named Pipe
IPC, backed by Ed25519 mod signing (`ring`) and a live encrypted TLS 1.3 QUIC two-client
multiplayer prototype (`quinn`), plus reproducible Windows release packaging.

## Documents

- `architecture.md` — `HostOrchestrator` ownership graph and lifecycle.
- `ipc-and-vertical-slice.md` — Authenticated IPC commands and live playable vertical slice.
- `signing-and-multiplayer.md` — Ed25519 mod package signing and encrypted QUIC prototype.
- `packaging-and-release.md` — Release directory layout, SHA-256 manifest, install/upgrade/uninstall.
- `limitations.md` — Honest hardware/backend/signing/distribution status (no overstated claims).
