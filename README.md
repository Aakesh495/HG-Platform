# HG Platform

**HG Platform** is a modular, Rust-based Windows gaming platform developed by **HATTODI**, pairing a lightweight `MIT`-licensed desktop launcher (**HG Launcher**) with an isolated `LGPL-3.0-or-later` native engine runtime (**HG Native Runtime** / `hg-core`) communicating over authenticated local Windows Named Pipe IPC v1.

> © 2026 HATTODI. See `LICENSES/` for license details.

---

## Workspace Architecture

| Layer | Crates | License | Responsibility |
|---|---|---|---|
| Desktop Shell | `apps/hg-launcher` | `MIT` | `egui`/`eframe` UI, SQLite persistence, Minecraft Java launching, mod/skin management, diagnostics UI |
| Platform Core | `crates/hg-platform-core`, `crates/hg-security`, `crates/hg-logging`, `crates/hg-network`, `crates/hg-hardware` | `MIT` | Paths, atomic config, DPAPI/AES-GCM crypto, secret redaction, rotated logging, networking, hardware discovery |
| IPC & Supervision | `crates/hg-ipc`, `crates/hg-runtime-api`, `crates/hg-runtime-manager` | `MIT` | Authenticated Named Pipe IPC v1, runtime state validation, process supervision |
| Runtime Adapters | `runtimes/hg-runtime-java`, `runtimes/hg-native-client` | `MIT` | Minecraft Java launch adapter (Vanilla/Fabric/Quilt/Forge/NeoForge), native IPC client & JSON diagnostics DTO |
| Native Runtime Host | `runtimes/hg-native-bin` (`hg-native.exe`) | `LGPL-3.0-or-later` | Out-of-process native runtime hosting `hg-core::Engine`, `ChunkStoreSubsystem`, and `SimdComputeSubsystem` |
| Engine Foundations | `engines/hg-core`, `engines/hg-performance`, `engines/hg-chunk-store`, `engines/hg-simd` | `LGPL-3.0-or-later` | Safe (`#![forbid(unsafe_code)]`) core engine, telemetry registry/timing/slow ring, crash-safe sector store, portable SIMD unpacker |

The `MIT` launcher never links against `LGPL-3.0-or-later` engine crates. All cross-boundary communication uses length-framed, token-authenticated `hg-ipc` v1 messages.

---

## Key Features (Implemented)

- **Accounts & Security:** Offline & Microsoft profiles, DPAPI/AES-GCM token protection, path traversal & zip-bomb guards, log secret redaction.
- **Minecraft Java Management:** Isolated instances, Vanilla/Fabric/Quilt/Forge/NeoForge support, Modrinth v2 browser, CurseForge search (user API key required), safe `.mrpack` import/export, atomic bounded backup snapshots, skin manager, Game Doctor, and bounded multiplayer server pings.
- **Core Engine (`hg-core`):** Validated config, lifecycle state machine, deterministic Kahn subsystem registry, fixed-timestep loop, bounded pull-based event bus, bounded worker pool with panic isolation, generational resource store, atomic logical memory budgets, and rolling diagnostics.
- **Live Native Diagnostics:** `hg-native.exe` exposes bounded `DiagnosticSnapshot` JSON under `GetStatus.engine`, rendered safely inside `hg-launcher`'s Runtimes view via a decoupled MIT-side DTO.
- **Verified CI:** Formatting, `cargo check`, `clippy -D warnings`, workspace unit/integration tests, release build, Rust `1.89.0` MSRV, `cargo-audit`, and `cargo-deny`.

---

## Build, Test & Verify (Windows 11 x64, MSRV Rust 1.89.0)

```powershell
# Check formatting
cargo fmt --all -- --check

# Check & lint (warnings denied)
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings

# Run tests
cargo test --workspace

# Build release binaries
cargo build --workspace --release

# Run release core engine performance baseline
cargo run -p hg-core --release --example perf_baseline

# Verify MIT / LGPL boundary (must return empty)
cargo tree -p hg-launcher -e normal | Select-String -Pattern 'hg-core|hg-performance|hg-simd|hg-chunk-store'
```

## Documentation

- Phase 0 Architecture Study: `docs/architecture/phase-0/`
- Phase 1 / 1.1 Foundation & Hardening: `docs/architecture/PHASE_1_ARCHITECTURE.md`, `docs/architecture/phase-1-1/`
- Phase 2 Architecture & Audit: `docs/architecture/phase-2/`
- Phase 3 Product Roadmap & Reports: `docs/architecture/phase-3/`
- Phase 4 Product Architecture, Packaging & Audit: `docs/architecture/phase-4/`
- Phase 5 Reports & Audits: `docs/architecture/phase-5/`, `docs/architecture/audits/PHASE_0_TO_5_FULL_AUDIT.md`
- Legacy prototype (archived, read-only): `legacy-electron/`
