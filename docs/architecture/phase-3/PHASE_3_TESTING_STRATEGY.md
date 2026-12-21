# HG Platform — Phase 3 Testing & Verification Strategy

## 1. Engineering Standards (Non-Negotiable)

Every Phase 3.x milestone must pass:
- Rust `edition = "2021"`, MSRV `1.89.0` (verified in CI `MSRV (Rust 1.89.0)` job).
- `#![forbid(unsafe_code)]` preserved in `engines/hg-core`.
- `cargo fmt --all -- --check` (exit `0`).
- `cargo check --workspace --all-targets` (exit `0`).
- `cargo clippy --workspace --all-targets -- -D warnings` (exit `0`).
- `cargo test --workspace` (0 failures; never weaken or delete tests).
- `cargo doc -p hg-core --no-deps` (0 warnings).
- `cargo build --workspace --release` (exit `0`).
- `cargo audit` (0 unaddressed vulnerabilities) and `cargo deny check advisories bans licenses sources`.
- MIT/LGPL boundary check:
  ```powershell
  cargo tree -p hg-launcher -e normal | Select-String -Pattern 'hg-core|hg-performance|hg-simd|hg-chunk-store'
  # Must return EMPTY
  ```

---

## 2. Test Pyramid

| Layer | Purpose | Constraints |
|---|---|---|
| **Unit tests** | Validate pure logic, bounds, state machines, serialization, error variants | Deterministic, parallel-safe, zero network, zero `sleep` assumptions |
| **Component / Subsystem tests** | Exercise `SubsystemContext`, `ChunkStoreSubsystem`, `SimdComputeSubsystem`, `.mrpack` roundtrip, manifest verification | Use `tempfile::tempdir()` only; never touch real user data |
| **IPC & Integration tests** | Validate live `hg-native.exe` Named Pipe auth, confinement, `GetStatus.engine`, crash recovery, graceful shutdown | Ephemeral unique pipe names & temp dirs |
| **Soak & Stress tests** | Verify bounded queues/rings, rotation across `MAX_TIMINGS`, concurrent memory reservations, thread/handle stability | Long-running variants marked `#[ignore]` for targeted runs |
| **Hardware Benchmarks** | Establish real p50/p95/p99 latency, throughput, and idle CPU on target Windows APU hardware | Report exact CPU/RAM/OS/commit/command; never invent numbers |

---

## 3. Golden Schema Test (MIT ↔ LGPL Boundary Safety)

Because `hg-launcher` / `hg-native-client` (`MIT`) must **never** depend on `hg-core` (`LGPL-3.0-or-later`), Phase 3.3 introduces a golden JSON fixture representing `DiagnosticSnapshot` serialized by `hg-core`. Both sides test against the same JSON contract (additive-only evolution; missing optional fields default gracefully).

---

## 4. Honesty & Evidence Rules

- Every claimed test count, benchmark figure, or CI status must come from actual command output in the same milestone.
- Debug test runtimes are never presented as production release benchmarks.
- Pre-existing ignored tests (e.g., live Minecraft launch benchmarks) remain documented honestly.
