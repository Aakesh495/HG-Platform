# Phase 14 Honest Limitations & Readiness Boundaries

1. **Graphics backend:** `hg-native.exe` currently renders live engine-state `FramePacket`s through
   `HeadlessGraphicsBackend`. Although `wgpu 22.1.0` and `winit 0.30.13` exist in `Cargo.lock`
   (transitive deps), a physical GPU window/swapchain presentation loop was **not** integrated into
   `hg-graphics` in this phase (`Graphics: NOT READY` for visual play).
2. **Audio output:** `hg-audio` defaults to `NullAudioBackend`. Real hardware speaker output via
   `--features cpal-backend` (`cpal 0.18.2`) is **not verified** in CI `cargo-deny` or on physical
   audio hardware (`Audio: NOT READY` for default release playback).
3. **Multiplayer scope:** Live TLS 1.3 QUIC handshake, authoritative command validation, invalid
   command rejection, snapshot replication, and clean disconnect are verified in the two-client
   loopback prototype (`quic_multiplayer_e2e`). Full internet multiplayer (NAT traversal, stateless
   DDoS retry tokens, delta-compressed world/chunk streaming, reconnect state replay) is not yet
   built. Plain TCP/UDP helpers remain unencrypted.
4. **Installer & code signing:** Reproducible ZIP + hash-verifying PowerShell installer/uninstaller
   are implemented and tested. `HG-Platform-Setup.exe` (NSIS/Inno/WiX) and Authenticode signing are
   unavailable on this host (`signtool`/`makensis`/`iscc`/`wix` not installed).
5. **Licensing & public distribution:** Automated `cargo-deny`/`cargo-audit` pass, and all notices
   are bundled in `dist/HG-Platform-v{version}/`, but human legal counsel review is required before
   public/commercial binary distribution (`Public Distribution: NOT READY`).
6. **Logical vs. OS RSS:** Memory budgets remain logical estimates; Windows Job Objects supervise
   process trees, not hard per-script RSS.
