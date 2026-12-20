# HG Platform — Source Provenance Ledger (Phase 1.1)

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
| `crates/hg-runtime-manager` | Phase 1 + Phase 1.1 lock-free-across-await refactor | — | Original | `MIT` |
| `runtimes/hg-runtime-java` | Phase 1 adapter | — | Original | `MIT` |
| `runtimes/hg-native-client` | Phase 1.1 split from `hg-runtime-native` | — | Original | `MIT` |
| `engines/hg-simd` | Horizon (`horizon-simd`) | `crates/horizon-simd/src/*.rs` @ `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711` | **Adaptation** | `LGPL-3.0-or-later` |
| `engines/hg-chunk-store` | Horizon (`horizon-chunk-store`) | `crates/horizon-chunk-store/src/{lib,vfs,sector/*}.rs` @ `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711` | **Adaptation** | `LGPL-3.0-or-later` |
| `engines/hg-performance` | Horizon (`horizon-perf-format`) | `crates/horizon-perf-format/src/{counters,slow,timing}.rs` @ `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711` | **Adaptation** | `LGPL-3.0-or-later` |
| `runtimes/hg-native-bin` | Phase 1.1 split host binary (`hg-native.exe`) | — | Combined Work | **`LGPL-3.0-or-later`** |

> **Note:** In Phase 1.1, `runtimes/hg-runtime-native` was split into `runtimes/hg-native-client` (`MIT`) and `runtimes/hg-native-bin` (`LGPL-3.0-or-later`) so that manifest license declarations match actual binary linkage and `apps/hg-launcher` no longer depends on any `LGPL-3.0-or-later` crate even transitively.
