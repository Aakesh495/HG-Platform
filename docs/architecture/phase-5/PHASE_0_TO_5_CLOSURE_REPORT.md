# HG Platform — Phase 0–5 Gap Closure Report

## Verdict: **COMPLETE WITH LIMITATIONS**

All actionable code, safety, UI-wiring, and documentation gaps identified in [PHASE_0_TO_5_FULL_AUDIT.md](file:///C:/Users/aakes/OneDrive/Desktop/Launcher/docs/architecture/audits/PHASE_0_TO_5_FULL_AUDIT.md) (which remains untouched) are now closed and verified locally on Windows. Changes remain **unstaged** on branch `phase-2/hg-core-engine` (base HEAD `8d77b415e5cc40832e6961cf5c03bbaa7b0c6cca`). No commits, pushes, resets, or Phase 6 work were performed, and all pre-existing unrelated untracked files were preserved intact.

---

## 1. Original Open Findings & Final Status

| ID | Original Audit Finding | Final Status | Fix & Acceptance Evidence |
|---|---|---|---|
| **M-1** | `ui/mods.rs` ran `create_backup_snapshot` synchronously on UI thread and silently swallowed errors (`if let Ok(path)`) during mod profile switch | **CLOSED** | Added `apply_mod_profile_with_backup` in `mod_manager/profiles.rs` (aborts switch with error if backup fails), dispatched off-thread via `spawn_blocking` in `app/state.rs` (`AppEvent::ModProfileSwitchDone`). Test: `apply_mod_profile_with_backup_aborts_on_backup_failure_and_previews_without_mutating`. |
| **M-2** | `scan_local_mod_dependencies` ran synchronously *after* `apply_mod_profile_entries` instead of warning *before* switching | **CLOSED** | Added non-mutating `scan_local_mod_dependencies_for_profile` in `mod_manager/dependencies.rs`, run off-thread before switching (`AppEvent::ModProfilePreviewDone`). When issues exist, `ui/mods.rs` displays `CONFIRM SWITCH` (**Apply Anyway** / **Cancel**) without touching `mods/`. Tested in `apply_mod_profile_with_backup_aborts_on_backup_failure_and_previews_without_mutating`. |
| **M-3** | `ConfirmAction::DeleteBackup` in `app/application.rs` checked uncanonicalized `p.starts_with(&allowed_root)` before `fs::remove_file` | **CLOSED** | Added `hg_security::remove_backup_file_if_confined` (canonicalizes root & target, rejects symlinks, non-regular files, and `..` escapes), wired into `app/application.rs`. Test in `hg_security::tests::verify_zip_integrity_and_recover_interrupted_staging`. |
| **L-1** | `ui/mods.rs` `Open Download` checked `starts_with("https://")` instead of `is_trusted_modrinth_url` | **CLOSED** | Replaced with `crate::security::is_trusted_modrinth_url(&item.download_url)` with explicit blocked-host error toast. |
| **L-2** | `relink_game_exe` surfaced a raw SQLite `UNIQUE` error on path collision | **CLOSED** | `database/connection.rs::relink_game_exe` checks conflicting `id != ?2` rows first and returns a friendly message naming the conflicting game title. Tested in `launch_arg_validation_and_v6_profiles_and_perf_sessions`. |
| **L-3** | `ui/performance.rs` `Save Session` estimated `started_at` as `now - sample_count * 2500ms` | **CLOSED** | Added `timestamp_ms: Option<i64>` to `TelemetryPoint`, `TelemetryHistory::push_at`, and `window_bounds_ms()` in `crates/hg-hardware/src/lib.rs`; wired real timestamps in `app/state.rs` and `ui/performance.rs`. Tested in `telemetry_history_enforces_capacity_and_clamps_percentages`. |
| **L-4** | `auto_check_updates` label implied active startup check; empty-URL click overwrote `last_update_check_at` | **CLOSED (Honest UX)** | Updated checkbox label in `ui/settings.rs` to state HTTPS feed & keys requirement; `AppEvent::UpdateCheckFinished` uses `checked_at_ms: Option<i64>` so empty-URL clicks do not record a fake check timestamp. |
| **L-5** | `README.md` only linked Phase 2/3 docs | **CLOSED** | Added links to Phase 0, Phase 1/1.1, Phase 4, Phase 5, and `PHASE_0_TO_5_FULL_AUDIT.md`. |
| **L-6** | Pre-existing local GNU `winres` warning, `WorkerPool` `active` gauge mirror lag (P2.10 L-2), logical-only `MemoryBudgetManager`, `diagnostics_snapshot` cold-path sort (`664 µs` p50) | **Documented (Unchanged)** | Non-blocking, pre-existing items left intact to avoid unnecessary hot-path churn. |

---

## 2. Files Changed in This Closure Pass
- `crates/hg-security/src/lib.rs` (`remove_backup_file_if_confined` + test)
- `crates/hg-hardware/src/lib.rs` (`TelemetryPoint.timestamp_ms`, `push_at`, `window_bounds_ms` + test)
- `apps/hg-launcher/src/database/connection.rs` (friendly relink conflict error)
- `apps/hg-launcher/src/mod_manager/{dependencies,mod,profiles}.rs` (`scan_local_mod_dependencies_for_profile`, `apply_mod_profile_with_backup` + tests)
- `apps/hg-launcher/src/services/game_library.rs` (relink conflict test)
- `apps/hg-launcher/src/app/{application,state}.rs` (confined backup delete, off-thread pre-switch preview/backup/apply events, real sample timestamps, `Option<i64>` update timestamp)
- `apps/hg-launcher/src/ui/{mods,performance,settings}.rs` (pre-switch confirmation card, trusted Modrinth URL check, real session timestamps, honest update label)
- `README.md` (updated doc index)

All 23 modified files remain **unstaged** (`git diff --cached --stat` empty).

---

## 3. Final Local Validation (Single Workspace Run)

| Check | Command | Exit | Result |
|---|---|---:|---|
| Formatting | `cargo fmt --all -- --check` | `0` | **PASS** |
| Workspace Check | `cargo check --workspace --all-targets` | `0` | **PASS** (`winres` GNU warning only) |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` | `0` | **PASS** (`winres` GNU warning only) |
| Full Workspace Tests | `cargo test --workspace --no-fail-fast` | `0` | **PASS — 38 suites, 195 passed, 0 failed, 10 ignored** |
| Core Engine Docs | `cargo doc -p hg-core --no-deps` | `0` | **PASS** |
| Release Build | `cargo build --workspace --release` | `0` | **PASS (4m 56s; `winres` GNU warning only)** |
| MIT/LGPL Boundary | `cargo tree -p hg-launcher -e normal` & `hg-native-client` | `0` | **PASS (0 LGPL matches)** |
| Dependency Delta | `git diff -- Cargo.toml Cargo.lock` | `0` | **PASS (empty — 0 new deps)** |
| `unsafe` Audit | `git diff \| Select-String "^\+.*unsafe "` | `0` | **PASS (0 `unsafe` code blocks added; only error message text `"unsafe"`)** |

> **Ignored tests (10 total):** `hg-chunk-store` daily test (1), `hg-launcher::launch_benchmark` (2 — real MC/APPDATA), `hg-launcher::live_verification` (5 — real MC/APPDATA/online APIs), `hg-native-bin::reliability_soak` (1 — verified separately in prior audit at **1/1 passed in 9.49s**), `hg-simd` doc-test (1).

---

## 4. GitHub Actions CI Status (Separate)
- **Current unstaged working tree:** **`NOT RUN`**
- **Latest remote CI run:** `50820771556` — `docs(architecture): complete Phase 4 final audit` (`8d77b41`, `push`, `2026-12-21T14:20:06Z`, `success`).

---

## 5. Verification Type Breakdown
- **Verified with automated disposable fixtures/tempdirs:** Steam VDF/ACF discovery & dedup, game/mod profile CRUD & pre-switch abort on backup failure, non-mutating pre-switch dependency preview, `.mrpack` export/import, backup restore & confined delete, world & mod staging recovery, Modrinth SHA-1 update check (mock HTTP `200`/`503`), manifest verification & URL/userinfo rejection, SQLite `v5 -> v6` migration & WAL rollback, `TelemetryHistory` real timestamps, and 10k IPC soak (`9.49s`).
- **Not exercised live (safety / headless environment):** Interactive desktop GUI walkthrough, real Minecraft launches (`live_verification`/`launch_benchmark`), real Steam library launch, and live Modrinth/HTTPS update feed calls.

---

## 6. Remaining Blockers, External Setup & Proposed Deferrals Requiring Approval
1. **Original Phase 5 master prompt (`PLAN NOT FOUND`):** Please share the verbatim Phase 5 prompt if line-by-line acceptance sign-off against the original text is required.
2. **CI execution:** Requires your approval to commit and push these 23 modified files + Phase 5 docs so `Windows`, `MSRV 1.89.0`, `cargo-audit`, and `cargo-deny` run remotely.
3. **External / security-sensitive setup:** Offline Ed25519 signing key ceremony, Authenticode certificate, and live HTTPS release feed URL (`PACKAGING_BLUEPRINT.md`). **Requires separate security review before embedding trusted keys or enabling self-updates.**
4. **Proposed deferrals (carried from Phase 4.9 — confirm approval to keep deferred):**
   - Optional Windows PDH/DXGI live GPU %, temperatures, and 3rd-party game FPS (currently honestly marked `UNSUPPORTED`).
   - `accesskit` screen-reader support (requires isolated `eframe` 0.30+ upgrade to avoid `quick-xml` 0.30.0 CVE).
   - CurseForge file install / `.zip` export parity and incremental differential backups.
   - Pre-existing L-6 notes (`WorkerPool` `active` gauge mirror lag, logical-only `MemoryBudgetManager`, `diagnostics_snapshot` cold-path sort, local GNU `winres` warning).

---

## 7. Conclusion: **COMPLETE WITH LIMITATIONS**
All actionable audit defects (`M-1`, `M-2`, `M-3`, `L-1`–`L-5`) are fixed, wired into the UI, and verified locally (**38 suites — 195 passed, 0 failed, 10 ignored**, Clippy clean, docs clean, release build green, zero new dependencies, clean MIT/LGPL separation). Remaining items are strictly external/approval-gated (CI push, original Phase 5 prompt, production signing keys, live GUI/game verification, and approved Phase 4.9 deferrals). Do **not** begin Phase 6 without approval.
