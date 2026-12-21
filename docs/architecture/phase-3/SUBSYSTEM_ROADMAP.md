# HG Platform — Phase 3 Incremental Engineering Roadmap

Each milestone is small, independently testable, and gated by `fmt`, `check`, `clippy -D warnings`, `test`, `doc`, `release`, `MSRV 1.89.0`, `cargo-audit`, `cargo-deny`, and license-boundary verification.

---

## Phase 3.1 — Engine Hygiene & Phase 2.10 Remediation

- **Objective:** Close Phase 2.10 findings **M-1, M-2, L-1, L-3, L-4, L-6** before building Phase 3 subsystems.
- **Scope:** Wire dynamic memory subsystem gauges to engine `Registry`, remove dead `used_gauges`, add per-subsystem timing + slow spans + auto-rotation in `Engine::step_frame`, add `acknowledge_errors()`, cap `subsystem_timings`, and replace `Instant::now() + timeout` with `checked_add`.
- **Crates Affected:** `engines/hg-core` only.
- **Dependencies:** Phase 2.10 complete (`0a33422`).
- **Unit / Integration Tests:** Dynamic budget gauge appears in `DiagnosticSnapshot::counters`; `step_frame` populates sorted subsystem timings & slow spans; auto-rotation prevents `None` after cap; `Duration::MAX` timeouts do not panic; `acknowledge_errors()` restores `Healthy`.
- **Acceptance Criteria:** Zero new deps, zero `unsafe`, all existing 143+ tests pass, CI 4/4 green.
- **Risks:** Low — isolated internal improvements.

---

## Phase 3.2 — Rich `SubsystemContext` & Managed Native Subsystems

- **Objective:** Resolve **M-3** and migrate `hg-native-bin`'s raw `SectorStore` and SIMD probe into managed `hg-core::Subsystem` implementations.
- **Scope:** Extend `SubsystemContext<'a>` with optional borrowed `events`, `workers`, `memory`, `diagnostics`; implement `ChunkStoreSubsystem` (`hg-chunk-store`) and `SimdComputeSubsystem` (`hg-simd`) inside `runtimes/hg-native-bin`; register them with declared dependency order and reverse-order durable `sync()` on shutdown.
- **Crates Affected:** `engines/hg-core`, `runtimes/hg-native-bin`.
- **Dependencies:** Phase 3.1.
- **Unit / Integration Tests:** Subsystem accessing all `SubsystemContext` services inside `init`/`fixed_update`; `ChunkStoreSubsystem` init failure triggers clean `EngineState::Failed` unwind; `ipc_lifecycle.rs` regression passes unchanged.
- **Acceptance Criteria:** `hg-native-bin` no longer holds raw `chunk_store: Option<SectorStore>` outside `Engine::subsystems()`; IPC v1 backwards compatibility preserved.
- **Risks:** Borrow-checker friction around disjoint `Engine` fields (mitigated by splitting `timed` runner borrow from `SubsystemContext`).

---

## Phase 3.3 — Launcher Native Runtime Diagnostics UI

- **Objective:** Surface the real `DiagnosticSnapshot` JSON emitted by `hg-native.exe` (`GetStatus.engine`) inside `hg-launcher`.
- **Scope:** Add typed deserialization model (MIT-side DTO matching JSON schema — **zero** dependency on `hg-core`!) in `runtimes/hg-native-client` or `apps/hg-launcher/src/ui/runtimes.rs`; display engine state, health badge, uptime, worker pool counters, logical memory usage/peak, subsystem timings, and recent errors.
- **Crates Affected:** `runtimes/hg-native-client`, `apps/hg-launcher`.
- **Dependencies:** Phase 3.1 (for populated subsystem timings and dynamic gauges).
- **Unit / Integration Tests:** JSON parsing tests against real `DiagnosticSnapshot` fixture (including missing/older fields defaulting safely); UI compiles cleanly with zero Clippy warnings.
- **Acceptance Criteria:** `cargo tree -p hg-launcher -e normal` returns **0** matches for LGPL engine crates.
- **Risks:** Schema drift between LGPL `DiagnosticSnapshot` and MIT DTO (mitigated by shared golden JSON fixture test).

---

## Phase 3.4 — Hardware Baseline Benchmarks & Performance Report

- **Objective:** Replace theoretical performance notes with real measured numbers on Windows APU hardware (Ryzen 7 5825U reference).
- **Scope:** Add Criterion or standalone non-flaky benchmark harness under `benches/` or `engines/hg-core/benches/` measuring: `FixedTimestepClock::step`, `EventBus::publish` fan-out (1/4/16 subscribers), `WorkerPool` throughput & idle CPU, `MemoryBudgetManager` 8-thread contention, `hg-simd` unpack kernels, and `hg-native.exe` Named Pipe heartbeat RTT.
- **Crates Affected:** `engines/hg-core` (`dev-dependencies` only, if approved) or standalone benchmark binary.
- **Dependencies:** Phase 3.2.
- **Tests / Verification:** Record exact hardware, OS, commit hash, and command output; zero fabricated numbers.
- **Acceptance Criteria:** Baseline report committed under `docs/architecture/phase-3/BENCHMARK_BASELINE.md`; idle `hg-native.exe` CPU verified near 0%.
- **Risks:** Noisy measurements on laptops (mitigated by plugged-in power state, warm-up runs, and reporting variance/p50/p95).

---

## Phase 3.5 — Bounded Launcher Concurrency & Core Product Hardening

- **Objective:** Fix remaining rough edges in `apps/hg-launcher` discovered during the Phase 3.0 product audit.
- **Scope:** Replace detached `std::thread::spawn` pings in `ui/multiplayer.rs` with bounded Tokio/semaphore-limited tasks; add `.mrpack` export and pre-update backup snapshot helper (incremental, scoped cleanly); update root `README.md` to accurately document the active Rust workspace instead of the legacy Electron app.
- **Crates Affected:** `apps/hg-launcher`, `README.md`.
- **Dependencies:** None (can run independently after Phase 3.3).
- **Unit / Integration Tests:** Bounded ping concurrency test; `.mrpack` export → import roundtrip test; backup snapshot restore test.
- **Acceptance Criteria:** Zero unbounded thread spawning in multiplayer view; accurate root `README.md`.
- **Risks:** Scope creep — strictly limit modpack work to export + backup snapshot (defer full CurseForge parity).

---

## Phase 3.6 — Signed Release & Update Verification Architecture

- **Objective:** Add safe, verifiable release/update manifest checking without silent auto-execution.
- **Scope:** Define versioned JSON update manifest schema with SHA-256 checksums (and optional Authenticode/Ed25519 signature verification hook), HTTPS-only download via `hg-network`, dry-run check & user notification in `hg-launcher` Settings/Dashboard.
- **Crates Affected:** `crates/hg-platform-core`, `crates/hg-network`, `crates/hg-security`, `apps/hg-launcher`.
- **Dependencies:** Phase 3.5.
- **Unit / Integration Tests:** Tampered hash rejected, downgrade rejected (unless opt-in), malformed manifest rejected, HTTP (non-TLS) URL rejected.
- **Acceptance Criteria:** Fail-closed verification; zero automatic execution of unverified binaries.
- **Risks:** Key management complexity (mitigated by shipping verification + checksum checking first before auto-replace).

---

## Phase 3.7 — Native Runtime Reliability & Soak Verification

- **Objective:** Validate sustained multi-hour-equivalent reliability of `hg-native.exe` + `hg-launcher` IPC supervision.
- **Scope:** Automated crash-restart backoff test in `hg-runtime-manager`, extended IPC soak harness (10,000+ heartbeats + simulated invalid frames + oversized frames + unauth probes), and `DiagnosticSnapshot` rotation soak.
- **Crates Affected:** `crates/hg-runtime-manager`, `runtimes/hg-native-bin` (tests).
- **Dependencies:** Phase 3.2, 3.3.
- **Acceptance Criteria:** Zero handle/thread leaks, bounded memory growth, secrets absent from logs, all failure modes fail closed.
- **Risks:** Flaky timing tests in CI (mitigated by deterministic thresholds and separating long soak tests behind `#[ignore]`).

---

## Phase 3.8 — Phase 3 Final Audit & Phase 4 Planning

- **Objective:** Full independent audit matching Phase 2.10 rigor, consolidating benchmarks, security review, licensing review, and Phase 4 scope (e.g., native rendering/world prototype).
- **Deliverables:** `docs/architecture/phase-3/PHASE_3_FINAL_AUDIT.md`, CI green 4/4 jobs, decision (`READY` / `READY WITH LIMITATIONS` / `NOT READY`).
