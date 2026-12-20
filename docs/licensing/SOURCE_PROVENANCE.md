# HG Platform — Source Provenance Ledger

| Workspace Member | Origin | Upstream Path / Commit | Integration Type | License |
|---|---|---|---|---|
| `apps/hg-launcher` | HG Launcher v1.1.0 (HATTODI) | — | Original | `MIT` |
| `crates/hg-platform-core` | HG Launcher (`cache.rs`) + new Phase 1 | — | Original | `MIT` |
| `crates/hg-security` | HG Launcher (`src/security/mod.rs`) | — | Original | `MIT` |
| `crates/hg-logging` | HG Launcher (`src/utils/logging.rs`) | — | Original | `MIT` |
| `crates/hg-network` | HG Launcher (`src/network/mod.rs`) | — | Original | `MIT` |
| `crates/hg-hardware` | HG Launcher (`src/core/hardware.rs`) | — | Original | `MIT` |
| `crates/hg-ipc` | New Phase 1 | — | Original | `MIT` |
| `crates/hg-runtime-api` | New Phase 1 | — | Original | `MIT` |
| `crates/hg-runtime-manager` | New Phase 1 | — | Original | `MIT` |
| `runtimes/hg-runtime-java` | New Phase 1 adapter | — | Original | `MIT` |
| `engines/hg-simd` | Horizon (`horizon-simd`) | `crates/horizon-simd/src/*.rs` @ `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711` | **Adaptation** | `LGPL-3.0-or-later` |
| `engines/hg-chunk-store` | Horizon (`horizon-chunk-store`) | `crates/horizon-chunk-store/src/{lib,vfs,sector/*}.rs` @ `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711` | **Adaptation** | `LGPL-3.0-or-later` |
| `engines/hg-performance` | Horizon (`horizon-perf-format`) | `crates/horizon-perf-format/src/{counters,slow,timing}.rs` @ `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711` | **Adaptation** | `LGPL-3.0-or-later` |
| `runtimes/hg-runtime-native` | New Phase 1 host binary linking `engines/hg-*` | — | Combined Work | `LGPL-3.0-or-later` (binary distribution envelope) |

## Candidate Evaluation Decisions (Commit `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711`)

| Candidate Upstream Component | Decision | Reasoning |
|---|---|---|
| `crates/horizon-simd` | **ADAPT** (integrated) | Zero dependencies, strict IEEE-754 parity, `AVX2` Zen 3 support, `#![deny(unsafe_code)]` outside leaf modules |
| `crates/horizon-chunk-store` | **ADAPT** (integrated) | Only 1 dep (`xxhash-rust`), crash-safe durable sector store with Windows directory flush support |
| `crates/horizon-perf-format` (`counters`, `slow`, `timing`) | **ADAPT** (integrated) | Clean lock-free telemetry primitives; stripped `prost`/`protox` build-time codegen |
| `crates/horizon-threads` | **REFERENCE ONLY** (Phase 2) | Pulls patched `libmimalloc-sys` targeting MSVC POPCNT workaround |
| `crates/horizon-client-render` (`gfx/`, shaders) | **REFERENCE ONLY** (Phase 2+) | `gfx.rs` is 20,529 lines with 27 internal deps and patched `wgpu 31`/`naga 31` |
| `crates/horizon-world` | **REFERENCE ONLY** (Phase 2+) | 449 files, tight coupling to Minecraft 26.4 parity |
| `crates/horizon-mod-wasm` | **REFERENCE ONLY** (Phase 2+) | Pulls `wasmtime 50` + 10 internal crates |
| `dxcompiler.dll` | **REJECT (for now)** | Separate Microsoft Software License Terms with distributor indemnification |
| Removed historical GPL/derived ports | **REJECT (permanently)** | OpenJDK/Iris-derived code excluded permanently |
