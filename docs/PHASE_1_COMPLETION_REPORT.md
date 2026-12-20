# HG Platform — Phase 1 Completion Report

## 1. Executive Summary

Phase 1 successfully evolved **HG Launcher (`v1.1.0`)** into a modular **11-member Rust Cargo workspace** (`HG Platform`) with a working versioned local IPC protocol (`hg-ipc`), runtime API (`hg-runtime-api`), multi-runtime supervisor (`hg-runtime-manager`), isolated Java runtime adapter (`hg-runtime-java`), and standalone **`hg-native.exe`** runtime executable (`hg-runtime-native`).

Existing Minecraft Java functionality, user data layout, security protections, and UI identity are preserved. No upstream copyleft source code was copied into the Phase 1 workspace.

## 2. Implemented Workspace Members

| Member | Type | Role |
|---|---|---|
| `apps/hg-launcher` | bin/lib (`HG-Launcher-Rust.exe`) | Desktop shell (`egui 0.29`), existing Java launcher + new **Runtimes** tab |
| `crates/hg-platform-core` | lib | `PlatformPaths`, `PlatformConfig`, `TtlCache`, `PlatformError`, `PlatformState` |
| `crates/hg-security` | lib | DPAPI/AES `SecretProtector`, hashing, path/zip-slip guards, URL allowlist, `OnceLock` `redact_secrets` |
| `crates/hg-logging` | lib | Bounded `MemoryLogStore`, `tracing` init, 5 MiB size-rotated redacted file logging |
| `crates/hg-network` | lib | `reqwest` client, resumable hash-verified downloader, `DownloadProgress` |
| `crates/hg-hardware` | lib | Fast/CIM hardware detection, GPU classifier, persistent `TelemetrySampler` |
| `crates/hg-ipc` | lib | Protocol v1 length-prefixed JSON framing over local Windows Named Pipes |
| `crates/hg-runtime-api` | lib | `GameRuntime` async trait, validated `RuntimeState` machine, health & errors |
| `crates/hg-runtime-manager` | lib | Multi-runtime registry, discovery, start/stop, crash isolation, bounded logs |
| `runtimes/hg-runtime-java` | lib | `JavaRuntimeAdapter`, Java discovery, portable `classpath_separator()` |
| `runtimes/hg-runtime-native` | bin/lib (`hg-native.exe`) | Standalone native runtime executable + `NativeRuntimeAdapter` IPC client |

## 3. Targeted Audit Fixes Completed

1. **JRE Download Checksum Verification (`apps/hg-launcher/src/minecraft/java.rs`):** Queries Adoptium v3 metadata API and enforces SHA-256 verification before extracting managed JRE archives.
2. **Asset Download Error Surfacing (`apps/hg-launcher/src/minecraft/assets.rs`):** Tracks and returns asset download failures instead of silently ignoring errors.
3. **Portable Classpath Separator (`apps/hg-launcher/src/minecraft/launcher.rs`):** Uses `hg_runtime_java::classpath_separator()` instead of hardcoded `";"`.
4. **Regex Compilation Caching (`crates/hg-security/src/lib.rs`):** Compiles secret-redaction regexes once via `OnceLock`.
5. **Log Rotation (`crates/hg-logging/src/lib.rs`):** Adds 5 MiB rollover (`*.log.1`) to file logging.
6. **Persistent Telemetry Sampler (`crates/hg-hardware/src/lib.rs`):** Reuses a single `sysinfo::System` handle across polls instead of calling `System::new_all()` every cycle.
7. **Removed Forced IPv4 Bind (`crates/hg-network/src/lib.rs`):** Allows dual-stack/IPv6 connections cleanly.
8. **Safety Documentation (`crates/hg-security/src/lib.rs`):** Added explicit `// SAFETY:` comments for all Windows DPAPI calls (`6` unsafe lines total).

## 4. Verification Summary

- **`cargo fmt --check`:** Passed.
- **`cargo check --workspace`:** Passed (`0` errors, `0` Rust warnings).
- **`cargo test --workspace --lib`:** **18 passed, 0 failed** (`hg-ipc` 5/5, `hg-logging` 2/2, `hg-platform-core` 3/3, `hg-runtime-api` 2/2, `hg-runtime-java` 2/2, `hg-runtime-manager` 1/1, `hg-security` 3/3).
- **`cargo test -p hg-runtime-native --test ipc_lifecycle`:** **1 passed, 0 failed** (full real `hg-native.exe` Named Pipe handshake, early `START` rejection, heartbeat, status, stop, graceful shutdown, log creation).
- **`cargo test -p hg-launcher --test migration_suite`:** **10 passed, 0 failed**.
- **`cargo clippy` (10 Phase 1 crates, `--all-targets -- -D warnings`):** **Passed (`0` warnings, `0` errors)**.
- **`cargo clippy -p hg-launcher --lib --bins -- -D warnings`:** 22 pre-existing style lints remain in legacy `hg-launcher` files (intentionally deferred to avoid unrelated rewrites); the new `runtimes.rs` UI file is warning-free.
- **Release Builds (`cargo build --release --workspace`):**
  - `HG-Launcher-Rust.exe`: `17,337,344` bytes (`LauncherTourExit=0`, `13/13` views rendered).
  - `hg-native.exe`: `2,158,080` bytes (`HG Native Runtime v0.1.0 (IPC protocol v1)`).
- **Live Java Tests Not Re-Run in Phase 1:** `launch_benchmark` and `live_verification` (require live `%APPDATA%\HG-Launcher` Minecraft session).

## 5. Known Limitations & Next Phase Boundary

- `hg-launcher` still uses an unbounded `AppEvent` channel internally (converting to bounded channel is planned alongside the Phase 2 `AppState` decomposition).
- On Windows GNU (`stable-x86_64-pc-windows-gnu`), building `chrono`/`webbrowser` requires `dlltool` + binutils assembler (`w64devkit\bin`) on `PATH`, while linking uses rustup's self-contained MinGW linker; `winres` emits a non-fatal warning when `windres` is absent.
- Phase 1 intentionally stops at platform foundation and IPC runtime integration. Graphics, world, physics, ECS, audio, multiplayer, mod, and scripting engines remain scoped for Phase 2+.
