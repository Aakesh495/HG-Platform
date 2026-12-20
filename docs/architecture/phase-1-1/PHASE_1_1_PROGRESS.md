# HG Platform — Phase 1.1 Progress Tracker

**Branch:** `phase-1.1/hardening-compliance` (branched from `330b758ae4ddc34019116ff9f3f5b73bb19a0d98`)  
**Scope:** Hardening, Security, Licensing & Compliance (no Phase 2 HG Core Engine implementation).

## Workstreams

| # | Workstream | Priority | Status | Notes |
|---|---|---|---|---|
| 1 | Windows IPC Security (user-SID DACL, CSPRNG session auth, timeouts, path confinement) | CRITICAL | DONE | Protected SDDL `D:P(A;;GA;;;{sid})(A;;GA;;;SY)`, `OsRng` 256-bit token, `read_frame_timeout(10s)`, `validate_confined_dir()` |
| 2 | Licensing & Workspace Separation (`hg-native-client` MIT vs `hg-native-bin` LGPL-3.0-or-later) | CRITICAL | DONE | 15-member workspace; `hg-launcher` has zero `engines/*` dependencies |
| 3 | Process Supervision & Resource Cleanup (Job Object, `Drop`, `RuntimeManager` locks, probe errors) | HIGH | DONE | `ProcessJob` (`KILL_ON_JOB_CLOSE`), sync `RwLock` never held across `.await`, explicit store errors |
| 4 | Database & Migration Hardening (duplicate-column filter, strict `quick_check`, txn, WAL backup) | HIGH | DONE | `rusqlite::backup::Backup`, `BEGIN IMMEDIATE..COMMIT`, strict `is_duplicate_column_error()` |
| 5 | Code Quality & CI (`fmt`, 22 clippy lints, MSRV, unit tests, `.github/workflows/ci.yml`) | MEDIUM | DONE | `cargo fmt --all -- --check` = 0; `cargo clippy --all-targets -- -D warnings` = 0; MSRV `1.89` |
| 6 | Performance & Threading (bounded channel, persistent telemetry worker, polling, measurements) | MEDIUM | DONE | `BoundedEventSender(512)`, `hg-telemetry` Condvar worker, 10s process-list cache |
| 7 | Final Regression, Verification, Docs & GitHub Push | HIGH | DONE | 70 passed, 0 failed, 1 ignored; release binaries built; pushing branch |
