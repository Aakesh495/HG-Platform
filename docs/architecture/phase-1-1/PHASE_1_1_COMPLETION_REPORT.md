# HG Platform — Phase 1.1 Completion Report

**Branch:** `phase-1.1/hardening-compliance` (from `330b758ae4ddc34019116ff9f3f5b73bb19a0d98`)  
**Verdict:** **`PHASE 1.1 VERIFIED WITH CONDITIONS`** *(see Known Limitations below: CI has not yet executed on GitHub runners, MSRV `1.89` validated via Clippy rather than an installed `1.89.0` toolchain, and long-duration soak / live Minecraft launch benchmarks were not re-run in this pass.)*

## 1. Workstream Completion Summary

| # | Workstream | Status | Key Changes |
|---|---|---|---|
| 1 | Windows IPC Security | DONE | Protected user-SID DACL (`D:P(A;;GA;;;{sid})(A;;GA;;;SY)`), `OsRng` 256-bit `HG_NATIVE_SESSION_TOKEN` auth with `subtle::ConstantTimeEq`, `read_frame_timeout(10s)` / `write_frame_timeout(5s)`, canonicalized `validate_confined_dir()`, log newline sanitization, `Read::take()` zip-bomb cap |
| 2 | Licensing & Workspace Separation | DONE | Split `runtimes/hg-runtime-native` into `runtimes/hg-native-client` (`MIT`, zero `engines/*` deps) and `runtimes/hg-native-bin` (`LGPL-3.0-or-later`, `hg-native.exe`). Workspace now has **15** members. Updated `LICENSE_INVENTORY.md`, `SOURCE_PROVENANCE.md`, `THIRD_PARTY_NOTICES.md`, `LICENSING_COMPLIANCE.md` |
| 3 | Process Supervision & Resource Cleanup | DONE | Added Windows `ProcessJob` (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`), synchronous `Drop` cleanup on `ActiveNativeSession`, refactored `RuntimeManager` to sync `RwLock` never held across `.await`, removed silent chunk-store write/sync error discards |
| 4 | Database & Migration Hardening | DONE | Explicit `BEGIN IMMEDIATE ... COMMIT` migrations, strict `is_duplicate_column_error()`, removed `PRAGMA quick_check(1)` `"ok"` fallback, WAL-consistent `rusqlite::backup::Backup` with post-backup verification & sidecar cleanup on rollback |
| 5 | Code Quality & CI | DONE | `cargo fmt --all -- --check` clean, all 22+ Clippy lints resolved (`-D warnings` passes across all 15 crates & targets), declared & inherited `rust-version = "1.89"`, added unit tests in `hg-hardware`, `hg-network`, `hg-native-client`, `hg-launcher` lib, created `.github/workflows/ci.yml`, fixed `.gitignore` rule that hid `apps/hg-launcher/src/minecraft/` |
| 6 | Performance & Threading | DONE | Replaced `unbounded_channel()` with `BoundedEventSender(512)` + saturation tracking, replaced per-2.5s `std::thread::spawn` with persistent `hg-telemetry` Condvar worker cleanly joined on `Drop`, throttled `ProcessesToUpdate::All` to 10s cache |
| 7 | Final Regression & Verification | DONE | 70 passed, 0 failed, 1 ignored; release build succeeded (`HG-Launcher-Rust.exe` `17,330,176` bytes, `hg-native.exe` `2,554,368` bytes) |

## 2. Verification Results

- `cargo fmt --all -- --check`: **PASS (exit 0)**
- `cargo metadata --format-version 1 --no-deps`: **PASS (15 members, DAG, MSRV `1.89`, clean MIT/LGPL split)**
- `cargo clippy --offline --workspace --all-targets -- -D warnings`: **PASS (exit 0, 0 warnings/errors across all crates)**
- `cargo build --offline --workspace --release`: **PASS (exit 0, `1m 39s`)**
- **Automated Tests:** **70 passed, 0 failed, 1 ignored**
  - `hg-chunk-store` (lib): 12 passed, 1 ignored (`vfs::relative_durable_mkdir_syncs_the_working_directory_name`)
  - `hg-hardware` (lib): 2 passed
  - `hg-ipc` (lib): 7 passed (sandbox) + 1 passed (`windows_named_pipe_dacl_handshake_heartbeat_and_shutdown`, verified outside restricted sandbox token — sandbox token itself received `ERROR_ACCESS_DENIED`, proving DACL enforcement)
  - `hg-launcher` (lib): 4 passed
  - `hg-logging` (lib): 2 passed
  - `hg-native-client` (lib): 3 passed
  - `hg-network` (lib): 2 passed
  - `hg-performance` (lib): 4 passed
  - `hg-platform-core` (lib): 3 passed
  - `hg-runtime-api` (lib): 2 passed
  - `hg-runtime-java` (lib): 2 passed
  - `hg-runtime-manager` (lib): 1 passed
  - `hg-security` (lib): 3 passed
  - `hg-simd` (lib): 11 passed
  - `hg-native-bin` (`ipc_lifecycle`): 1 passed (outside sandbox; verified missing token, invalid token, path escape rejection, token absent from logs, live SIMD/chunk-store/telemetry, clean shutdown)
  - `hg-launcher` (`migration_suite`): 10 passed
- **Release binary smoke check:** `target\release\hg-native.exe --version` → `HG Native Runtime v0.1.0 (IPC protocol v1, SIMD: avx2) | --version elapsed: 180.07 ms`.

## 3. Known Limitations / Conditions

1. `cargo-audit` and `cargo-deny` are not installed locally; automated transitive vulnerability/license scanning is not yet in CI.
2. Declared MSRV `1.89` was verified via Clippy `incompatible_msrv` rather than compiling with an installed `1.89.0` toolchain.
3. GitHub Actions CI (`.github/workflows/ci.yml`) will execute for the first time upon push to `phase-1.1/hardening-compliance`.
4. Live Minecraft Java launches (`launch_benchmark`, `live_verification`) and multi-minute idle CPU/RAM/IPC p99 soak benchmarks were not executed in this pass.
5. One non-fatal unused-dependency warning remains on `crates/hg-runtime-manager/Cargo.toml` (`tokio` is only used in `#[cfg(test)]`).
6. Non-fatal GNU `winres` warning persists when building `apps/hg-launcher` without `windres.exe`.
7. **`.gitignore` discovery:** Unanchored `minecraft/` had excluded `apps/hg-launcher/src/minecraft/*.rs` from Git tracking in Phase 1; fixed to `/minecraft/` and included cleanly in Phase 1.1 so CI builds succeed from a fresh clone.
