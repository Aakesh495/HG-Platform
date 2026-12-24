# Testing and Validation

## Automated Test Suite (`hg-entity`)

All `hg-entity` tests pass with `0` failures and `0` ignored:

| Suite | File | Count | Coverage |
|---|---|---|---|
| Unit tests | `engines/hg-entity/src/entity.rs` | 1 | `slot_retires_permanently_at_max_generation_without_wrapping` (`u32::MAX` retirement without generation wrap-around) |
| Integration tests | `engines/hg-entity/tests/entity_engine_tests.rs` | 6 | Full lifecycle (`Created` -> `Active` -> `PendingDestroy` -> `Recycled`, stale rejection); world isolation & capacity bounds; `SparseSet` & `EntityWorld` CRUD/cleanup; single/multi/mutable/exclusion queries, `A == B` aliasing rejection, deferred destroy flush; scheduler ordering, enable/disable, error propagation, cycle detection, partial-init unwind, reverse teardown; `hg_core::Engine` mounting with `MemoryBudgetManager` reserve/release, `hg_performance::Gauge` series verification, `WorldContextHook`, `PhysicsBridge`, and JSON diagnostics round-trip |
| Doc tests | `hg-entity` | 0 | Clean compilation |

**Total `hg-entity` tests:** 7 passed; 0 failed; 0 ignored.

## Full Workspace Validation Results

Executed on a single working tree snapshot (`phase-6/hg-entity-engine`, Windows 11, `x86_64-pc-windows-gnu`, `rustc 1.100.1`):

| Check | Command | Result |
|---|---|---|
| Formatting | `cargo fmt --all -- --check` | PASS (exit 0) |
| Workspace check | `cargo check --workspace --all-targets` | PASS (exit 0; pre-existing local GNU warning `hg-launcher@1.1.0: winres compile failed: program not found`) |
| Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | PASS (exit 0; zero warnings in `hg-entity`) |
| Workspace tests | `cargo test --workspace --no-fail-fast` | PASS — **203 passed; 0 failed; 10 ignored** across 42 suites (single workspace run; no overlapping package runs added) |
| Documentation | `cargo doc -p hg-core -p hg-entity --no-deps` | PASS (exit 0; 0 warnings) |
| Release build | `cargo build --workspace --release` | PASS (exit 0; pre-existing local GNU `winres` warning only) |

## Safety, Licensing & Boundary Verification

- **`unsafe` audit (`engines/hg-entity/src/*.rs`):** `#![forbid(unsafe_code)]` enforced at crate root; `Select-String '\bunsafe\b'` matched only doc comments.
- **License provenance:** `hg-entity` declares `license = "LGPL-3.0-or-later"`.
- **MIT/LGPL boundary check:**
  - `cargo tree -p hg-launcher -e normal | Select-String 'hg-core|hg-entity|hg-performance|hg-simd|hg-chunk-store'` → **0 matches**
  - `cargo tree -p hg-native-client -e normal | Select-String 'hg-core|hg-entity|hg-performance|hg-simd|hg-chunk-store'` → **0 matches**
- **Dependency changes:** Only the new internal workspace member `hg-entity` was added to `Cargo.toml` and `Cargo.lock`. Zero external crates were added or upgraded.

## Ignored Tests

All 10 ignored tests across the workspace are pre-existing (none in `hg-entity`), including `hg-chunk-store::vfs::relative_durable_mkdir_syncs_the_working_directory_name` and `hg-simd` doc-test on `kernel`.
