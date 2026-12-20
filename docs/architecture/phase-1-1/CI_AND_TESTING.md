# HG Platform — CI & Testing Guide (Phase 1.1)

## 1. GitHub Actions Workflow

Added [`.github/workflows/ci.yml`](../../../.github/workflows/ci.yml) running on `windows-latest` for pull requests and pushes to `main` / `phase-**`:
- `cargo fmt --all -- --check`
- `cargo metadata --format-version 1 --no-deps`
- `cargo check --workspace --all-targets`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `cargo build --workspace --release`

## 2. MSRV Declaration

Declared `rust-version = "1.89"` in root `Cargo.toml` `[workspace.package]` and inherited across all 15 workspace crates.
- Why `1.89` (not `1.85`): Clippy's `incompatible_msrv` check verified that `engines/hg-simd` uses AVX-512 intrinsics (`__mmask16`, `_mm512_*`) stabilized in Rust `1.89.0`.
- Local toolchain tested: `rustc 1.100.1 (20ddd0171 2026-11-25)`. Compiling on an actual Rust `1.89.0` toolchain was **not** executed locally (only checked via Clippy MSRV lint).

## 3. New Unit Tests Added in Phase 1.1

- `hg-ipc`: session token generation/expiry/revocation/constant-time eq, confined directory escape rejection, partial-frame timeout, Windows Named Pipe protected DACL verification, log field newline sanitization.
- `hg-native-client`: missing executable lookup, adapter capabilities, Windows Job Object creation (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`).
- `hg-native-bin` (`ipc_lifecycle`): missing token rejection, wrong token rejection, unconfined `data_dir` rejection, token absent from logs, live SIMD/chunk-store/telemetry lifecycle.
- `hg-hardware`: GPU vendor/iGPU classification, cached process-refresh throttling.
- `hg-network`: `make_progress` clamping, `build_http_client` construction.
- `hg-launcher` lib: bounded event channel saturation tracking, strict duplicate-column error filter, WAL-mode online backup + integrity + rollback, corrupted DB rejection.
