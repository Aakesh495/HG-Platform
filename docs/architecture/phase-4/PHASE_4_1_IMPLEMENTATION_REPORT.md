# Phase 4.1 Implementation Report — Product Foundation & Shared Infrastructure

## Objective
Introduce minimal shared DTOs, safe atomic zip-restore staging, and reusable UI state helpers needed by Phases 4.2–4.7.

## Changes Made
- **`crates/hg-platform-core/src/lib.rs`:** Added `MetricKind` (`Measured`, `Estimated`, `Unsupported`), `GameSource`, `GameEntryStatus`, `GameEntryDto`, `UpdateCheckState`, and JSON roundtrip test.
- **`crates/hg-security/src/lib.rs`:** Added `extract_zip_to_staged_and_swap` (extracts into sibling `.hg-stage`, swaps out existing directory to `.hg-prev`, restores `.hg-prev` on swap error, rejects zip-slip/symlinks/corrupt archives without touching existing data) + 2 regression tests.
- **`apps/hg-launcher/src/ui/components.rs`:** Added `metric_badge`, `loading_state_card`, and `error_banner`.

## Verification
- `cargo fmt --all -- --check`: PASS
- `cargo clippy -p hg-platform-core -p hg-security -p hg-launcher --all-targets -- -D warnings`: PASS
- `cargo test -p hg-platform-core -p hg-security`: 4/4 + 13/13 passed
- MIT/LGPL boundary: PASS (0 LGPL matches)
- Zero new crates added to `Cargo.lock`.
