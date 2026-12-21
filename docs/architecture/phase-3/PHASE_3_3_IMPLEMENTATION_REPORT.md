# HG Platform — Phase 3.3 Implementation Report (Live Native Engine Diagnostics in Launcher)

> **Branch:** `phase-2/hg-core-engine`  
> **Parent Commit (Phase 3.2 fix):** `8ff6fb2be1c90a68e325a205651953ff41a41827`  
> **Crates:** `runtimes/hg-native-client`, `apps/hg-launcher` (`MIT`)

---

## 1. Summary

- **MIT-Side JSON DTO (`runtimes/hg-native-client/src/diagnostics.rs`):** Added `NativeEngineDiagnosticsDto` (with nested frame/worker/memory/subsystem/error DTOs) and `parse_engine_diagnostics(&serde_json::Value)` with **zero dependency** on `hg-core` (`LGPL-3.0-or-later`).
  - Uses `#[serde(rename_all = "camelCase", default)]` so missing optional fields default cleanly and unknown future fields are ignored safely.
  - Rejects missing/malformed `"engine"` objects, sanitizes untrusted display strings (strips control characters, caps length at `256`), clamps non-finite/negative timing numbers, and bounds `subsystems` / `recent_errors` to `64` entries.
- **IPC Query (`NativeRuntimeAdapter::fetch_engine_diagnostics`):** Queries `IpcCommand::GetStatus` over the authenticated Named Pipe (`Ok(None)` when runtime is not active).
- **Launcher UI (`apps/hg-launcher/src/ui/runtimes.rs`, `src/app/state.rs`):**
  - Added `native_runtime_adapter`, `native_diagnostics`, `native_diagnostics_error`, `native_diagnostics_loading`, and `AppEvent::NativeDiagnosticsUpdated`.
  - Renders a responsive **"Live Native Engine Diagnostics"** card with Loading / Empty / Error / Healthy / Degraded / Unhealthy states, engine state pill, uptime, frames/ticks/dropped/slow counts, worker pool metrics, logical memory usage/peak/violations, per-subsystem timing breakdown, and bounded recent errors.
  - Refreshes asynchronously on button click ("Query Engine" / "Refresh Status") with zero UI blocking and zero busy polling.

## 2. Files Created & Modified
- **Created:** `runtimes/hg-native-client/src/diagnostics.rs`, `docs/architecture/phase-3/PHASE_3_3_IMPLEMENTATION_REPORT.md`
- **Modified:** `runtimes/hg-native-client/Cargo.toml` (`serde`, `serde_json` workspace deps), `runtimes/hg-native-client/src/lib.rs`, `apps/hg-launcher/src/app/state.rs`, `apps/hg-launcher/src/ui/runtimes.rs`, `Cargo.lock`

## 3. Verification Results
- `cargo fmt --all -- --check`: **PASS** (`0`)
- `cargo clippy -p hg-native-client -p hg-launcher --all-targets -- -D warnings`: **PASS** (`0`)
- License boundary (`cargo tree -p hg-launcher -e normal`): **PASS** (0 matches for `hg-core|hg-performance|hg-simd|hg-chunk-store`)
- `hg-native-client` unit tests (4 new DTO tests) & full workspace test/release suite: verified via GitHub Actions after push (local `windows-sys` test rebuild requires `dlltool.exe`).
