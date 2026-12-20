# HG Platform — Phase 1 Completion Report (With Selective Upstream Integration)

## 1. Executive Summary

Phase 1 evolved **HG Launcher (`v1.1.0`)** into a modular **14-member Rust Cargo workspace** (`HG Platform`) combining:
- Clean **MIT-licensed platform foundation** (`apps/hg-launcher`, `crates/*`, `runtimes/hg-runtime-java`).
- **Genuinely integrated, adapted, and tested engine crates** under `engines/` (`hg-simd`, `hg-chunk-store`, `hg-performance`, `LGPL-3.0-or-later`), selectively adapted from upstream commit `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711`.
- Standalone **`hg-native.exe`** runtime executable speaking **Windows Named Pipe IPC v1** (`hg-ipc`) and actively executing all three integrated engine modules at runtime.

## 2. Integrated Upstream Technology Verification

| HG Module | Original Source (`c2fa48c5...`) | Integration Type | Key Changes | Dependencies | License | Tests |
|---|---|---|---|---|---|---|
| `engines/hg-simd` | `crates/horizon-simd/src/*.rs` | **Adaptation** | Renamed `HORIZON_SIMD` → `HG_SIMD`, macro internal `__HorizonSimdKernel` → `__HgSimdKernel`; added `SimdCapabilitiesReport` / `detect_capabilities_report()` | `0` external deps | `LGPL-3.0-or-later` | **11/11 passed** |
| `engines/hg-chunk-store` | `crates/horizon-chunk-store/src/{lib,vfs,sector/*}.rs` | **Adaptation** | Renamed format magics `MCSR`/`MCSI`/`MCSC` → `HGSR`/`HGSI`/`HGSC`; updated recovery error text to HG Native Runtime; omitted uncopied fault-kit test harness | `xxhash-rust` (`xxh3`) | `LGPL-3.0-or-later` | **12 passed, 0 failed, 1 ignored** |
| `engines/hg-performance` | `crates/horizon-perf-format/src/{counters,slow,timing}.rs` | **Adaptation** | Removed `prost`, `prost-build`, `protox`, and `flate2` protobuf codegen; added `serde` derives for IPC JSON telemetry | `serde` | `LGPL-3.0-or-later` | **4/4 passed** |

## 3. Live Runtime Integration (`hg-native.exe`)

- **`hg_simd::detect_capabilities_report()`**: executed on startup and reported in `--version`, `HELLO`, `GET_RUNTIME_INFO`, and `GET_STATUS`.
- **`hg_chunk_store::sector::SectorStore`**: opened on `INITIALIZE` under `<data_dir>/native/worlds/hg-store-probe` using `RealVfs::new(SyncMode::Fsync)`; writes/reads/syncs a durable record and reports live `StoreStats`.
- **`hg_performance::{Registry, TimingRecorder, SlowRing}`**: measures real per-request IPC latency, request/heartbeat/error counts, exact tail-mean timings, and slow events over threshold; returned in `GET_STATUS`.

## 4. Branding & Licensing Compliance

- Application-facing UI, executable names, env vars (`HG_SIMD`), binary magics (`HGSR`/`HGSI`/`HGSC`), and logs use HG naming exclusively.
- Verbatim license texts are committed under `LICENSES/` (`LGPL-3.0.txt`, `GPL-3.0.txt`, `MIT.txt`).
- Provenance and attribution are preserved in `docs/licensing/THIRD_PARTY_NOTICES.md`, `docs/licensing/SOURCE_PROVENANCE.md`, `docs/licensing/LICENSE_INVENTORY.md`, and per-file provenance headers inside every adapted crate.
- `apps/hg-launcher` (`HG-Launcher-Rust.exe`) does not statically link `engines/hg-*`.

## 5. Verification Results

- **Platform workspace unit tests (`hg-ipc`, `hg-logging`, `hg-platform-core`, `hg-runtime-api`, `hg-runtime-java`, `hg-runtime-manager`, `hg-security`):** **18/18 passed**.
- **Integrated engine unit tests (`hg-simd` 11, `hg-chunk-store` 12 passed / 1 ignored, `hg-performance` 4):** **27 passed, 0 failed, 1 ignored**.
- **End-to-end `hg-native.exe` Named Pipe IPC test (`ipc_lifecycle`):** **1/1 passed** (verified real `simd`, `chunkStore`, and `telemetry` payloads + clean exit `0`).
- **Existing Java launcher regression suite (`migration_suite`):** **10/10 passed**.
- **Total automated tests passed in Phase 1:** **56 passed, 0 failed, 1 ignored**.
