# HG Platform — Source Provenance Ledger (Updated Phase 12)

| Workspace Member | Origin | Upstream Path / Commit | Integration Type | License |
|---|---|---|---|---|
| `apps/hg-launcher` | HG Launcher v1.1.0 (HATTODI) | — | Original | `MIT` |
| `crates/hg-platform-core` | HG Launcher (`cache.rs`) + Phase 1 | — | Original | `MIT` |
| `crates/hg-security` | HG Launcher (`src/security/mod.rs`) | — | Original | `MIT` |
| `crates/hg-logging` | HG Launcher (`src/utils/logging.rs`) | — | Original | `MIT` |
| `crates/hg-network` | HG Launcher (`src/network/mod.rs`) | — | Original | `MIT` |
| `crates/hg-hardware` | HG Launcher (`src/core/hardware.rs`) | — | Original | `MIT` |
| `crates/hg-ipc` | Phase 1 + Phase 1.1 security hardening | — | Original | `MIT` |
| `crates/hg-runtime-api` | Phase 1 | — | Original | `MIT` |
| `crates/hg-runtime-manager` | Phase 1 + Phase 1.1 refactor | — | Original | `MIT` |
| `runtimes/hg-runtime-java` | Phase 1 adapter | — | Original | `MIT` |
| `runtimes/hg-native-client` | Phase 1.1 split from `hg-runtime-native` | — | Original | `MIT` |
| `engines/hg-simd` | Horizon (`horizon-simd`) | `crates/horizon-simd/src/*.rs` @ `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711` | **Adaptation** | `LGPL-3.0-or-later` |
| `engines/hg-chunk-store` | Horizon (`horizon-chunk-store`) | `crates/horizon-chunk-store/src/{lib,vfs,sector/*}.rs` @ `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711` | **Adaptation** | `LGPL-3.0-or-later` |
| `engines/hg-performance` | Horizon (`horizon-perf-format`) | `crates/horizon-perf-format/src/{counters,slow,timing}.rs` @ `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711` | **Adaptation** | `LGPL-3.0-or-later` |
| `engines/hg-core` | Phase 2 (HG Platform) | — | Original | `LGPL-3.0-or-later` |
| `engines/hg-graphics` | Phase 3/5-cond (HG Platform) | — | Original | `LGPL-3.0-or-later` |
| `engines/hg-world` | Phase 4/5-cond (HG Platform) | — | Original | `LGPL-3.0-or-later` |
| `engines/hg-physics` | Phase 5 (HG Platform) | — | Original | `LGPL-3.0-or-later` |
| `engines/hg-entity` | Phase 6 (HG Platform) | — | Original | `LGPL-3.0-or-later` |
| `engines/hg-resource` | Phase 7 + Phase 10 additive APIs (HG Platform) | — | Original | `LGPL-3.0-or-later` |
| `engines/hg-audio` | Phase 8 (HG Platform) | — | Original | `LGPL-3.0-or-later` |
| `engines/hg-networking` | Phase 9 (HG Platform) | — | Original | `LGPL-3.0-or-later` |
| `engines/hg-mod-engine` | Phase 10 + 10.1 hardening (HG Platform) | — | Original | `LGPL-3.0-or-later` |
| `engines/hg-scripting-engine` | Phase 11 (HG Platform) | — | Original | `LGPL-3.0-or-later` |
| `engines/hg-gameplay-engine` | Phase 12 (HG Platform) | — | Original | `LGPL-3.0-or-later` |
| `runtimes/hg-native-bin` | Phase 1.1 split host binary (`hg-native.exe`) | — | Combined Work | **`LGPL-3.0-or-later`** |

> **Note:** `apps/hg-launcher` and `runtimes/hg-native-client` remain strictly `MIT` and do **not** link any `LGPL-3.0-or-later` crate (verified via `cargo tree -e normal`). `engines/*` crates do **not** depend on `crates/*`.
