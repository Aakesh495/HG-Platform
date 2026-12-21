# HG Platform — Phase 4 Overview

> **Phase Status:** Phase 4.0 — Architecture & Planning (documentation only; no production code modified)  
> **Baseline Commit:** `76cadaa422416bfc8ec6ed16b08e0def8aed3fd1` (`phase-2/hg-core-engine`)  
> **Prior Phase Verdict:** Phase 3.8 — `READY WITH LIMITATIONS`

## 1. Phase 4 Vision
Phase 4 transitions HG Platform from a technically solid Rust launcher + native engine foundation into a cohesive, trustworthy, and polished **Windows gaming platform** centered on:
- Unified game library discovery and launching (extending beyond Minecraft-only `installations`).
- Richer, safer mod/modpack management with named profiles, update checking, and DB-backed backup/restore.
- Honest, Windows-native hardware & runtime performance observability (strictly distinguishing **measured**, **estimated**, and **unsupported** metrics).
- Fail-closed, user-controlled application update checking built directly on Phase 3.6's `hg-security::manifest`.
- Refined `eframe`/`egui` UX, keyboard accessibility, and consistent loading/empty/error states — without introducing a new UI framework.

## 2. Product Objectives
1. **Multi-Game Readiness:** Allow Windows users to discover, register, inspect, and launch both Minecraft instances and custom/detected local Windows games from a single library.
2. **Safe Content Management:** Protect user game directories and mod setups through named mod profiles, conflict hints, atomic backup/restore, and verified `.mrpack`/CurseForge workflows.
3. **Trustworthy Telemetry:** Provide clear live CPU, RAM, disk/storage, static GPU/VRAM specs, optional Windows PDH/DXGI live GPU utilization where supported, and live `hg-native` engine diagnostics — never fabricating unsupported sensors or FPS numbers.
4. **Secure Update Experience:** Wire `LauncherSettings::auto_check_updates` and `last_update_check_at` to a fail-closed HTTPS manifest verifier with explicit user confirmation before staging or applying updates.
5. **Cohesive Desktop Polish:** Standardize UI state patterns, theme/contrast consistency, keyboard navigation, and background task responsiveness across all views.

## 3. Technical Objectives
- Preserve the **16-crate Rust workspace**, edition `2021`, MSRV `1.89.0`.
- Preserve the strict **MIT / LGPL-3.0-or-later boundary** (`hg-launcher` and `crates/*` remain MIT with zero dependency on `hg-core`, `hg-performance`, `hg-simd`, or `hg-chunk-store`).
- Preserve `#![forbid(unsafe_code)]` in `engines/hg-core` and avoid new `unsafe` code across MIT crates unless strictly required for documented Windows FFI.
- Keep all external I/O, filesystem walks, hashing, and archive work off the `egui` UI thread using bounded async/blocking concurrency.
- Minimize new dependencies; reuse existing workspace crates (`tokio`, `reqwest`, `rusqlite`, `sysinfo`, `ring`, `zip`, `winreg`, `windows-sys`, `eframe`/`egui`).
- Maintain idempotent, WAL-backed SQLite migrations with automatic verified backup and rollback (`apps/hg-launcher/src/database/migrations.rs`).

## 4. User-Facing Capabilities (Target End State)
- **Unified Game Library:** Auto-detect known local Windows game roots (opt-in scan) plus custom executable entries, artwork/icon caching, launch profiles, and broken/missing path warnings.
- **Enhanced Mod Manager:** Named mod profiles (switchable enable/disable sets), mod update checks, CurseForge install support (when user supplies an API key), and DB-indexed backup/restore UI.
- **Minecraft Reliability Polish:** World backup *restore* UI (complementing existing `backup_world_zip`), instance integrity re-check, and loader version migration guidance.
- **Honest Performance Dashboard:** Real-time ring-buffer charts for measured CPU/RAM, optional Windows GPU utilization/dedicated VRAM (labeled clearly when unavailable), and side-by-side live `hg-native` diagnostics.
- **Updates & Distribution (Dry-Run First):** Manual/opt-in update check using `hg-security::manifest`, release notes preview, artifact signature/SHA-256 verification status, and staged Windows packaging design.
- **Polished UX:** Consistent error/empty/loading components, improved keyboard focus/shortcuts, and verified layout stability via the existing `HG_UI_TOUR_DIR` visual tour hook.

## 5. Success Criteria
- Every Phase 4 milestone passes `cargo fmt --all -- --check`, `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo build --workspace --release`, `MSRV (1.89.0)`, `cargo-audit`, and `cargo-deny`.
- Zero MIT -> LGPL dependency leakage (`cargo tree -p hg-launcher -e normal` and `hg-native-client`).
- All destructive file operations (mod toggle/uninstall, restore, update staging) include validation and rollback or backup protection.
- No fake telemetry, no silent auto-execution of downloaded binaries, and no unhandled panics on malformed external inputs.

## 6. Non-Goals (Out of Scope for Phase 4)
- Replacing `eframe`/`egui` with another GUI toolkit (e.g., Tauri/Slint/Iced).
- Building a full 3D Minecraft-compatible native voxel renderer in `hg-native` (deferred to a dedicated engine phase).
- Storefront/payment processing, DRM bypass, or game piracy tools.
- Kernel-mode drivers or unsigned memory-injection FPS overlays for third-party games.
- Automatic silent self-updating without explicit user consent and provisioned production signing keys.
- Rewriting or removing existing Phase 1–3 Minecraft, IPC, or `hg-core` APIs.

## 7. Dependencies on Previous Phases
| Prior Phase | Capability Reused by Phase 4 | Status |
|---|---|---|
| Phase 1 / 1.1 | Modular Rust workspace, DPAPI secret storage, SQLite WAL backup/rollback, Windows Job Objects, authenticated Named Pipe IPC, `cargo-audit`/`cargo-deny` CI | Complete |
| Phase 2 (2.0–2.10) | `hg-core` engine lifecycle, subsystem registry, deterministic loop, event bus, worker pool, resource store, memory budget, diagnostics | Complete (`READY WITH LIMITATIONS`) |
| Phase 3 (3.0–3.8) | Engine hygiene (M-1/M-2/M-3/L-1/L-3/L-4/L-6), live native diagnostics DTO/UI, Windows perf baseline, bounded multiplayer pings, `.mrpack` export + backup snapshots, `hg-security::manifest` (Ed25519 + SHA-256), `hg-runtime-manager::recovery`, 10k IPC soak harness | Complete (`READY WITH LIMITATIONS`, CI 4/4 green) |
