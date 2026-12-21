# HG Platform — Phase 3.8 Independent Final Audit

## Decision: **READY WITH LIMITATIONS**

All Phase 3 milestones (**3.0 through 3.7**) are implemented, verified locally on Windows, pushed to `phase-2/hg-core-engine`, and green across all 4 GitHub Actions jobs (`Windows`, `MSRV (Rust 1.89.0)`, `Security Audit (cargo-audit)`, and `Dependency Policy (cargo-deny)`). No blocking defects were identified. Non-blocking operational items are documented under **Known Limitations & Remaining Risks** below.

---

## 1. Repository & History State
- **Branch:** `phase-2/hg-core-engine` (no `main` branch exists on local or `origin`).
- **Pre-audit HEAD:** `729837eaecbaa26b41b9dc6ff1e38ed4e5b6e01e` (Phase 3.7).
- **Pre-existing unrelated untracked paths preserved intact:**
  - `HG_PROGRESS.md`
  - `PHASE_1_1_FINAL_VERIFICATION.md`
  - `docs/architecture/audits/`
  - `docs/architecture/phase-1-1/PHASE_1_1_FINAL_VERIFICATION.md`

### Phase 3 Commit & CI Summary

| Milestone | Commit | CI Run | Status |
|---|---|---|---|
| Phase 3.0 — Roadmap Approval | `5f1fde4fbd9a458fd8049b5c1515eed669964f58` | [50789274599](https://github.com/Aakesh495/HG-Platform/actions/runs/50789274599) | success (4/4) |
| Phase 3.1 — Engine Hygiene | `270f2fb6a957ca2ad9ff86508a5caea62204a877` | [50790901147](https://github.com/Aakesh495/HG-Platform/actions/runs/50790901147) | success (4/4) |
| Phase 3.2 — Rich `SubsystemContext` & Native Workloads | `5c8540c3d0f17154f3b83f8eff8a256546f1c32c` | [50792412635](https://github.com/Aakesh495/HG-Platform/actions/runs/50792412635) | failure (caught `worker_pool` counter ordering race) |
| Phase 3.2 Fix — Counter Release Ordering | `8ff6fb2be1c90a68e325a205651953ff41a41827` | [50793067520](https://github.com/Aakesh495/HG-Platform/actions/runs/50793067520) | success (4/4) |
| Phase 3.3 — Live Launcher Diagnostics DTO & UI | `2e62532dda5862035a47b7ec8978936bfcb99d2a` | [50794345631](https://github.com/Aakesh495/HG-Platform/actions/runs/50794345631) | success (4/4) |
| Phase 3.4 — Windows Performance Baseline | `2bcaa96bf01582976d9dbfcd75ae91c97b4c31b6` | [50795261697](https://github.com/Aakesh495/HG-Platform/actions/runs/50795261697) | success (4/4) |
| Phase 3.5 — Bounded Concurrency & Game Management | `fb77a36330c69d3d09be665895c2d689ddd5dbb3` | [50796358933](https://github.com/Aakesh495/HG-Platform/actions/runs/50796358933) | success (4/4) |
| Phase 3.6 — Signed Release Manifest Verification | `c4c019a42a5d1e1b3f3cf136c4f5dfa159140475` | [50797457380](https://github.com/Aakesh495/HG-Platform/actions/runs/50797457380) | success (4/4) |
| Phase 3.7 — Lifecycle Recovery & IPC Soak Harness | `729837eaecbaa26b41b9dc6ff1e38ed4e5b6e01e` | [50798602333](https://github.com/Aakesh495/HG-Platform/actions/runs/50798602333) | success (4/4) |

Note: Commit `5c8540c` exposed a real `worker_pool` race where `resolve()` woke waiters before `completed`/`panicked`/`cancelled` counters were incremented; fixed immediately in `8ff6fb2` with `Ordering::Release` increments prior to resolving handles.

---

## 2. Architecture Audit
- **16-crate workspace boundaries:** Clean separation between `apps/hg-launcher`, MIT `crates/*`, `runtimes/hg-native-client` (`MIT`), `runtimes/hg-native-bin` (`LGPL-3.0-or-later`), and `engines/*` (`LGPL-3.0-or-later`).
- **Phase 2.10 findings resolved:** M-1 (`Engine::register_budget_subsystem`, persistent `Registry` gauges), M-2 (per-subsystem timing, slow spans, bounded rotation), M-3 (rich `SubsystemContext::with_services` + managed `ChunkStoreSubsystem` & `SimdComputeSubsystem`), L-1 (`checked_add` timeout deadlines in `worker_pool` and `hg-ipc::connect_client`), L-3 (dead `used_gauges` removed), L-4 (`unacknowledged_errors` + `acknowledge_errors()`), and L-6 (`MAX_SUBSYSTEM_TIMING_ENTRIES = 128`).
- **MIT/LGPL isolation:** Verified via `cargo tree`:
  - `hg-launcher -> LGPL engine crates`: **False (0 matches)**
  - `hg-native-client -> LGPL engine crates`: **False (0 matches)**
- **Concurrency & lifecycle:** Launcher multiplayer pings bounded via `Semaphore(4)` + 10s timeout + `spawn_blocking`. `hg-runtime-manager::recovery` enforces explicit-stop suppression, clean-zero non-restart, capped saturating exponential backoff, and stability-window resets.

---

## 3. Security & Licensing Audit
- **`hg-core` unsafe audit:** `#![forbid(unsafe_code)]` enforced; zero `unsafe` blocks in `engines/hg-core/src/*.rs`.
- **Signed manifest verification (`crates/hg-security/src/manifest.rs`):**
  - Uses existing locked `ring 0.17.14` (`ED25519`, already clarified in `deny.toml` as `MIT AND ISC AND OpenSSL`) — **zero new crates added to `Cargo.lock`**.
  - Domain-separated signatures (`b"HG-RELEASE-MANIFEST-V1\0" || manifest_json`), `#[serde(deny_unknown_fields)]`, key rotation & revocation, validity windows, strict semver + sequence anti-rollback, HTTPS-only URLs without userinfo, safe leaf filenames, and streaming SHA-256 + size verification.
  - Zero `unsafe` blocks and zero process spawning (`Command::new`) in `manifest.rs`.
- **Archive & secret safety:** `.mrpack` import enforces entry-count and byte limits against zip bombs; exports and backup snapshots use temp-file + `sync_all` + atomic rename and prune only `hg-backup-*.zip`. `hg-native` soak logs confirmed zero plaintext session token leakage.
- **Automated CI checks:** `cargo-audit` and `cargo-deny` pass on every Phase 3 milestone commit from 3.0 through 3.7 (zero ignored advisories).

---

## 4. Performance Audit
Measured `--release` baselines (AMD Ryzen 7 5825U, 16 GB RAM, Windows 11 Build `26300`, `rustc 1.100.1`; see `PHASE_3_4_PERFORMANCE_BASELINE.md`):
- `fixed_timestep_clock::step`: p50 `59 ns` (p99 `105 ns`)
- `engine::step_frame (2 subs)`: p50 `1,575 ns` (p99 `6,230 ns`)
- `event_bus pub+drain`: p50 `193 ns` (1 sub) / `280 ns` (4 subs) / `623 ns` (16 subs)
- `worker_pool roundtrip (2w)`: p50 `14,300 ns` (p99 `73,600 ns`)
- `resource_store reg+get+rem`: p50 `335 ns`
- `memory_budget reserve+drop (1t)`: p50 `158 ns`; 8-thread contention: `788,880 ops/s`
- `engine::diagnostics_snapshot`: p50 `664,000 ns` (cold-path; sorts timing vec on demand)
- Extended IPC soak (`native_ipc_extended_10k_heartbeat_soak`, debug build): 10,000 heartbeats + 10 reconnects + 10 `GetStatus` queries completed in **3.34s** with 0 failures.

---

## 5. Full Workspace Validation Results (Commit `729837e`)

| Check | Command | Result |
|---|---|---|
| Formatting | `cargo fmt --all -- --check` | **PASS** |
| Workspace check | `cargo check --workspace --all-targets` | **PASS** |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` | **PASS** |
| Core Engine Docs | `cargo doc -p hg-core --no-deps` | **PASS** |
| Workspace tests | `cargo test --workspace` | **PASS — 170 passed, 0 failed, 10 ignored (38 suites)** |
| Extended IPC soak | `cargo test -p hg-native-bin --test reliability_soak -- --ignored --nocapture` | **PASS — 1 passed, 0 failed (3.34s)** |
| Release build | `cargo build --workspace --release` | **PASS (1m 48s)** |
| MIT/LGPL boundary | `cargo tree -p hg-launcher` & `hg-native-client` | **PASS (0 LGPL matches)** |

---

## 6. Known Limitations & Remaining Risks
1. **Production release signing keys & live update wiring:** `hg-security::manifest` provides full fail-closed verification, but offline/CI signing key provisioning and live HTTPS update fetching UI are deferred until public release distribution begins.
2. **Cold-path snapshot sorting:** `diagnostics_snapshot` sorts timing records on demand (p50 `664 µs` — acceptable for infrequent polling, avoid calling per-frame).
3. **Logical memory accounting only:** `MemoryBudgetManager` tracks registered logical engine allocations, not OS process RSS.
4. **Local `winres` warning:** Pre-existing non-blocking `hg-launcher@1.1.0: winres compile failed: program not found` under the local GNU toolchain (CI Windows MSVC builds cleanly).
5. **Minor Phase 2.10 low finding L-2:** `WorkerPool`'s `active` gauge mirror can transiently lag exact `stats().active_workers` (`AtomicUsize`).
6. **Deferred product features:** Full CurseForge export parity and incremental/differential backup archives remain out of scope for Phase 3.

---

## 7. Phase 4 Readiness Recommendation
HG Platform is **READY WITH LIMITATIONS** to advance to Phase 4 (e.g., native rendering/world prototype, live update client wiring once signing keys are provisioned, and optional `diagnostics_snapshot` pre-sorting if polling frequency increases).
