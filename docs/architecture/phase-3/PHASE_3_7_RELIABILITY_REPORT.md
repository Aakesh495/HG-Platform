# Phase 3.7 Reliability Report — Lifecycle Recovery & IPC Soak Harness

## Objective
Add structured crash classification and bounded restart recovery to `hg-runtime-manager`, harden Named Pipe connection deadline arithmetic in `hg-ipc`, and provide a repeatable isolated Windows IPC reliability/soak test harness for `hg-native-bin`.

## Implementation Summary
1. **Crash Classification & Bounded Backoff (`crates/hg-runtime-manager/src/recovery.rs`, `lib.rs`):**
   - Added `ExitClassification` (`CleanUserShutdown`, `CleanZeroExit`, `CrashNonZero(i32)`, `TerminatedBySignal`, `IpcTimeout`, `StartupFailure`, `Unknown`).
   - Added `RestartPolicy` (default: `max_attempts = 3`, `initial_backoff = 1s`, `max_backoff = 30s`, `backoff_multiplier = 2`, `stability_reset_window = 60s`).
   - Added `RestartTracker` & `RestartDecision`:
     - Explicit user shutdown always suppresses auto-restart (even on non-zero exit during stop).
     - Clean exit `0` and startup failures do not auto-restart.
     - Backoff uses saturating arithmetic capped at `max_backoff`.
     - Failure streak resets only after sustained healthy uptime `>= stability_reset_window`.
   - Wired `RestartTracker` into `RuntimeManager` (`mark_started` on launch, `mark_user_shutdown` on `stop`, new `classify_exit` helper). Existing APIs remain unchanged.
2. **IPC Deadline Overflow Hardening (`crates/hg-ipc/src/lib.rs`):**
   - Replaced `tokio::time::Instant::now() + timeout` in `windows_pipe::connect_client` with `checked_add(timeout)` so extreme `Duration` values cannot panic.
3. **Isolated IPC Reliability & Soak Harness (`runtimes/hg-native-bin/tests/reliability_soak.rs`):**
   - Uses `tempfile::tempdir()` and unique Named Pipe names only; never touches user data.
   - `native_ipc_repeated_start_stop_and_malformed_frames`: 3 full restart cycles probing oversized frame headers (`> MAX_FRAME_BYTES`), zero-length frames, malformed JSON payloads, clean handshake + `GetStatus` + shutdown, and log token-leak verification.
   - `native_ipc_sustained_heartbeat_and_status_burst`: 200 sequential heartbeats with periodic `GetStatus` checks.
   - `native_ipc_extended_10k_heartbeat_soak` (`#[ignore]`): 10,000 sequential heartbeats, 10 pipe reconnects, 10 `GetStatus` snapshots, clean exit, and log secret check.

## Files Created
- `crates/hg-runtime-manager/src/recovery.rs`
- `runtimes/hg-native-bin/tests/reliability_soak.rs`
- `docs/architecture/phase-3/PHASE_3_7_RELIABILITY_REPORT.md`

## Files Modified
- `crates/hg-runtime-manager/src/lib.rs`
- `crates/hg-ipc/src/lib.rs`

## Verification Results
- `cargo fmt --all -- --check`: PASS
- `cargo clippy -p hg-runtime-manager -p hg-ipc -p hg-native-bin --all-targets -- -D warnings`: PASS
- `cargo test -p hg-ipc`: 8 passed, 0 failed
- `cargo test -p hg-runtime-manager`: 7 passed, 0 failed (6 new recovery tests)
- `cargo test -p hg-native-bin`: 4 passed, 0 failed, 1 ignored (`ipc_lifecycle` 1.18s, `reliability_soak` 0.68s)
- `cargo test -p hg-native-bin --test reliability_soak -- --ignored --nocapture`: 1 passed, 0 failed (`native_ipc_extended_10k_heartbeat_soak` completed in **3.34s** debug build with 0 errors and 0 leaked session tokens)
