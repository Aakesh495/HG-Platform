# HG Platform — Product Scope & Feature Inventory

> **Evidence Rule:** Every feature listed below is classified strictly against the actual Rust workspace on commit `0a33422`. Features described only in the legacy Electron `README.md` are **not** claimed as implemented in the active Rust application.

---

## 1. Product Purpose & Target Users

**HG Platform** is a lightweight, hardware-aware Windows 11 (64-bit) gaming platform developed by HATTODI, combining:
- A native Rust desktop shell (**HG Launcher**, `MIT`) for Minecraft: Java Edition management, accounts, mods, skins, diagnostics, and runtime orchestration.
- A sandboxed, crash-safe native engine runtime (**HG Native Runtime**, `LGPL-3.0-or-later`) executing reusable engine infrastructure (`hg-core`, `hg-chunk-store`, `hg-simd`, `hg-performance`) over authenticated local Named Pipe IPC.

**Primary Users:** Windows gamers (especially integrated-GPU / APU laptop users such as Ryzen 7 5825U / 16 GB systems) who want fast startup, low idle overhead, clean profile isolation, reliable crash recovery, and a path toward native engine-accelerated runtimes.

---

## 2. Classification Matrix

### 2.1 Implemented Features (Verified in Rust Workspace)

| Area | Location | Notes |
|---|---|---|
| Desktop shell & navigation (`egui`/`eframe`) | `apps/hg-launcher/src/app/`, `src/ui/` | Dashboard, Profiles, Versions, Mods, Modrinth Store, Modpacks, Skins, Multiplayer, Performance, Doctor, Runtimes, Downloads, Accounts, Settings |
| SQLite persistence & migrations | `apps/hg-launcher/src/database/` | `connection.rs`, `migrations.rs`, `models.rs` (`rusqlite 0.44`) |
| Platform paths & atomic config | `crates/hg-platform-core` | Legacy v1.1.0 directory preservation, `PlatformConfig::save_atomic`, `TtlCache` |
| Security primitives | `crates/hg-security` | DPAPI / AES-GCM encryption, path traversal validation, secret redaction |
| Rotated structured logging | `crates/hg-logging` | Redacted, rotated file logging |
| Hardware discovery | `crates/hg-hardware` | CPU/RAM/GPU inspection |
| HTTP networking utilities | `crates/hg-network` | Shared download/API helpers (`reqwest 0.12`, `rustls-tls`) |
| Authenticated Named Pipe IPC v1 | `crates/hg-ipc` | Session token auth, frame validation, read/write timeouts, path confinement |
| Runtime API & supervision | `crates/hg-runtime-api`, `crates/hg-runtime-manager` | Explicit `RuntimeState` validation, multi-runtime management, failure isolation |
| Java runtime adapter | `runtimes/hg-runtime-java`, `apps/hg-launcher/src/minecraft/` | Vanilla/Fabric/Quilt/Forge/NeoForge launch, Java detection, assets/libraries, world profiles |
| Native runtime IPC client | `runtimes/hg-native-client` | Connects MIT launcher to `hg-native.exe` over `hg-ipc` |
| Core Engine foundation (Phase 2) | `engines/hg-core` | `config`, `error`, `lifecycle`, `subsystem`, `engine_loop`, `events`, `worker_pool`, `resources`, `memory`, `diagnostics`, `engine` (`#![forbid(unsafe_code)]`) |
| Performance telemetry primitives | `engines/hg-performance` | Atomic `Registry`/`Counter`/`Gauge`, tail-mean `TimingRecorder` (+ `reset()`), `SlowRing` |
| Crash-safe chunk sector store | `engines/hg-chunk-store` | `SectorStore`, `RealVfs`, `SyncMode`, region allocation |
| Portable SIMD unpacker | `engines/hg-simd` | `x86`, `neon`, `wasm`, `scalar` dispatch, bit-packed voxel unpacker, CPU wisdom |
| Native runtime host | `runtimes/hg-native-bin` | `hg-native.exe` integrating `hg-core::Engine`, `hg-chunk-store`, `hg-simd`, `hg-performance` over authenticated IPC v1 |
| CI & compliance pipeline | `.github/workflows/ci.yml`, `deny.toml` | Windows `fmt`/`check`/`clippy`/`test`/`release`, MSRV `1.89.0`, `cargo-audit`, `cargo-deny` |

### 2.2 Partially Implemented Features

| Area | Location | Current Gap |
|---|---|---|
| Modpack Studio (`.mrpack`) | `apps/hg-launcher/src/ui/modpacks.rs` (55 lines) | Supports `.mrpack` **import** only; export, mod pinning, diffing, and automatic pre-update rollback snapshots are not yet built in Rust |
| CurseForge integration | `apps/hg-launcher/src/mod_manager/curseforge.rs` | Search works only with user-supplied API key; download/install & dependency resolution parity with Modrinth is incomplete |
| Native runtime diagnostics UI | `apps/hg-launcher/src/ui/runtimes.rs` | Displays basic runtime state; does not yet render the full `DiagnosticSnapshot` JSON exposed by `hg-native.exe` under `GetStatus.engine` |
| Multiplayer server pings | `apps/hg-launcher/src/ui/multiplayer.rs` | Add/delete/ping work, but spawn detached `std::thread::spawn` per ping without bounded concurrency |
| Native runtime engine subsystems | `runtimes/hg-native-bin/src/main.rs` | Hosts `hg_core::Engine`, but chunk store, SIMD unpacker, and worker pool are not yet wired as managed `hg_core::Subsystem` implementations |
| Engine per-subsystem diagnostics | `engines/hg-core/src/engine.rs`, `memory.rs` | See Phase 2.10 findings M-1, M-2, M-3 |
| Repository documentation | `README.md` | Still describes the legacy Electron launcher (`electron/core/*.ts`, `npm run ...`) rather than the active Rust workspace |

### 2.3 Planned Features (Phase 3 Roadmap)

- Phase 2.10 limitation fixes (M-1, M-2, M-3, L-1, L-3, L-4).
- Managed `hg-core::Subsystem` wrappers in `hg-native-bin` for `ChunkStoreSubsystem` (`hg-chunk-store`) and `SimdComputeSubsystem` (`hg-simd`).
- Asynchronous/worker-pooled native runtime tasks + typed IPC commands for bounded chunk/compute verification and diagnostics streaming.
- Launcher UI panel for live `hg-native` `DiagnosticSnapshot` health, subsystem timings, worker stats, and memory budgets.
- Real hardware baseline benchmark suite (Criterion or dedicated harness) measured on Windows APU hardware.
- Bounded ping worker / Tokio task execution in `ui/multiplayer.rs`.
- Signed release / self-update manifest verification architecture (design + verification layer before auto-install).
- Updated root `README.md` reflecting the active Rust platform.

### 2.4 Proposed Future Features (Phase 4+ — Explicitly Out of Scope for Phase 3)

- Full native 3D renderer / GPU abstraction (`wgpu` / Vulkan / D3D12).
- Physics, audio, ECS, world generation, and shader pipeline.
- Native multiplayer game protocol replacing Java runtime.
- Plugin/script sandboxing inside `hg-native`.
- Cross-platform Linux/macOS packaging (Windows 11 x64 remains primary target).
