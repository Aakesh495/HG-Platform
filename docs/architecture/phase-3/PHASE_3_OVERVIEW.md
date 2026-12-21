# HG Platform — Phase 3.0 Overview

> **Status:** Design & Documentation Only — **No Phase 3 code implemented yet.**  
> **Branch:** `phase-2/hg-core-engine`  
> **Base Commit:** `0a33422198ef574699de7ebb48dbe64d2c9d7ccf` (Phase 2.10 Final Audit: **`READY WITH LIMITATIONS`**)  
> **Target Platform:** Windows 11 (64-bit), Rust `edition = "2021"`, MSRV `1.89.0`

---

## 1. Strategic Objective

Phase 1 built the modular Rust workspace, IPC v1 protocol, security hardening, and MIT/LGPL licensing split. Phase 2 built the reusable `LGPL-3.0-or-later` core engine foundation (`engines/hg-core`) and integrated it cleanly into `hg-native-bin`.

**Phase 3 turns the validated Phase 2 foundation into a cohesive, observable, benchmarked Windows gaming platform** by:

1. **Closing the Phase 2.10 audit limitations** (M-1, M-2, M-3, L-1) cleanly before stacking Phase 3 subsystems on top.
2. **Hardening the native runtime bridge** so `hg-native.exe` evolves from an IPC probe host into a real subsystem-driven native runtime hosting chunk storage (`hg-chunk-store`), SIMD unpacking (`hg-simd`), background job scheduling (`hg-core::WorkerPool`), and live diagnostics (`DiagnosticSnapshot` rendered in `hg-launcher`).
3. **Establishing real baseline benchmarks** on target Windows hardware (AMD Ryzen 7 5825U reference APU) before tuning or adding heavy workloads.
4. **Completing core launcher product gaps** (documentation drift in `README.md`, unified telemetry view for `hg-native`, signed release/update architecture, bounded background thread handling, and improved modpack management).
5. **Preserving strict licensing boundaries**: `apps/hg-launcher` and `crates/*` remain `MIT`; `engines/*` and `runtimes/hg-native-bin` remain `LGPL-3.0-or-later`, communicating exclusively over hardened `hg-ipc` v1 Named Pipes.

---

## 2. Explicit Non-Goals for Phase 3.0

- Zero production source code changes.
- Zero modifications to existing Phase 2 architecture contracts without explicit approval.
- No speculative AAA rendering engine, custom GPU API, physics engine, or multiplayer game server protocol inside `hg-core`.
- No automatic start of Phase 3.1 until Phase 3.0 documentation is reviewed and approved.

---

## 3. Document Map

| Document | Purpose |
|---|---|
| [PRODUCT_SCOPE.md](PRODUCT_SCOPE.md) | Complete product inventory: Implemented vs Partial vs Planned vs Proposed |
| [PHASE_2_LIMITATIONS_PLAN.md](PHASE_2_LIMITATIONS_PLAN.md) | Root-cause analysis & remediation plan for M-1, M-2, M-3, and L-1 |
| [PHASE_3_ARCHITECTURE.md](PHASE_3_ARCHITECTURE.md) | System architecture across MIT Launcher, IPC Bridge, and LGPL Native Runtime |
| [SUBSYSTEM_ROADMAP.md](SUBSYSTEM_ROADMAP.md) | Incremental, independently testable milestones (Phase 3.1 – 3.8) |
| [PHASE_3_TESTING_STRATEGY.md](PHASE_3_TESTING_STRATEGY.md) | Verification pyramid, benchmark honesty rules, soak tests, and CI gates |
| [PHASE_3_RISK_REGISTER.md](PHASE_3_RISK_REGISTER.md) | Technical, licensing, security, and scope risks with mitigations |
| [PHASE_3_0_REVIEW.md](PHASE_3_0_REVIEW.md) | Final consistency check, file inventory, and Phase 3.0 gate decision |
