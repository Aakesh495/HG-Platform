# HG Platform — Phase 1 Readiness Assessment

> **Phase 0 Read-Only Analysis** | Decision Gate: **CONDITIONAL GO** (after resolving workspace & toolchain prerequisites)

## 1. Readiness Scorecard

| Area | Status | Notes |
|---|---|---|
| **Existing HG Launcher Stability** | **READY** | `HG-Launcher v1.1.0` builds cleanly, passes integration tests, verifies UI views, and launches Java Minecraft out-of-process with live launch telemetry. |
| **Architecture Blueprint** | **READY** | Two-workspace, IPC-separated design (`HG Platform` + `HG Native Runtime`) cleanly isolates dependencies, crashes, and licensing. |
| **Git Repository & CI Hygiene** | **BLOCKED (Action Required)** | Local workspace is not currently initialized as a Git repository with a verified HG-Launcher remote. Confirm the official HG-Launcher repository URL before publishing or starting Phase 1 branches. |
| **Windows Native Toolchain** | **PARTIAL** | `rustc 1.100.1` (`stable-x86_64-pc-windows-gnu`) satisfies MSRV `1.95`, but MSVC Build Tools + Windows SDK should be verified for native engine DX12/allocator/manifest compatibility. |
| **Licensing & Legal Sign-Off** | **PENDING** | Decide redistribution model for any LGPL-3.0-or-later components, optional DXC DLL terms, and HRTF dataset before importing any upstream files. |
| **Java Runtime Hardening** | **READY FOR PHASE 1** | Clear scoped list of extraction & reliability fixes identified without breaking user data or instances. |

## 2. Recommended Strategy Comparison

| Option | Description | Pros | Cons | Verdict |
|---|---|---|---|---|
| **Option A** | Merge all external engine crates into the HG Launcher workspace | Single build command | `wgpu 22` vs `31` conflicts, `edition 2021` vs `2024` churn, LGPL static-link exposure, huge compile times | **Reject** |
| **Option B** | Standalone native executable permanently separated from HG Launcher | Clean license & crash boundary, fastest first launch | Zero code sharing even for tiny pure-Rust utilities | Viable short-term |
| **Option C (Hybrid)** | **Standalone native executable launched via `hg-runtime-manager` IPC initially; selective clean-room/permissive crate integration later** | **Immediate safety, zero Java regression, clean licensing, fast iteration, long-term modularity** | Requires designing a small versioned IPC contract upfront | **Recommended** |

## 3. Proposed Phase 1 Scope (Once Approved)

Phase 1 should **NOT** attempt to build all 12 engines simultaneously. Focus strictly on a clean, verified platform foundation:

1. **Workspace Split (Zero Behavior Change):**
   - Extract `hg-platform-core` (security, network, config, cache, hardware probe, logging).
   - Extract `hg-runtime-manager` (`GameRuntime` trait, process supervisor, bounded IPC/events).
   - Extract `hg-runtime-java` (move `src/minecraft/`, `src/core/memory.rs`, Java mod manager, Game Doctor, and launch orchestration out of `src/ui/dashboard.rs`).
   - Keep `hg-shell` as a thin `egui` UI over `hg-runtime-manager`.
2. **Targeted Reliability & Hygiene Fixes:**
   - Replace unbounded `AppEvent` channel with bounded channel + explicit backpressure.
   - Cache redaction regexes with `OnceLock` and switch diagnostic logging to a buffered rotating `tracing-appender`.
   - Enforce checksum verification on managed JRE downloads and propagate asset download errors.
   - Persist `sysinfo::System` on a single telemetry worker thread.
   - Relabel synthetic compute benchmark scores accurately.
3. **Runtime Proof-of-Concept (IPC Contract Only):**
   - Build a tiny stub `hg-native.exe` that speaks the `hg-runtime-manager` IPC protocol (reports readiness, live telemetry, and clean shutdown) and validate launching **both** HG Java Runtime and the HG Native Runtime stub from the same HG Launcher shell.
4. **Verification Gate for Phase 2:**
   - All existing Java tests & real Minecraft launches pass with zero regressions.
   - Stub native executable launches, streams metrics, survives forced exit without crashing `hg-shell`, and respects hardware resource limits.
   - Legal/licensing checklist approved for whichever engine components Phase 2 adopts.

## 4. Explicit Stop Condition

Phase 0 stops here. **No Phase 1 implementation, refactoring, dependency changes, or file migrations have been started.** Awaiting explicit approval to proceed.
