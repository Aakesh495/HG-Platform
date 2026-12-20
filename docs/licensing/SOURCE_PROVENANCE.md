# HG Platform — Source Provenance Ledger

| Workspace Member | Origin | License | Upstream Code Copied? | Notes |
|---|---|---|---|---|
| `apps/hg-launcher` | Original HG Launcher v1.1.0 (HATTODI) | `MIT` | No | Migrated cleanly into `apps/hg-launcher/` |
| `crates/hg-platform-core` | Extracted from HG Launcher (`cache.rs`) + new Phase 1 code | `MIT` | No | Platform paths, config, errors, TTL cache |
| `crates/hg-security` | Extracted from HG Launcher (`src/security/mod.rs`) | `MIT` | No | Added `OnceLock` regex caching & safety comments |
| `crates/hg-logging` | Extracted from HG Launcher (`src/utils/logging.rs`) | `MIT` | No | Added 5 MiB size-based log rotation |
| `crates/hg-network` | Extracted from HG Launcher (`src/network/mod.rs`) | `MIT` | No | Shared `DownloadProgress`, removed forced IPv4 bind |
| `crates/hg-hardware` | Extracted from HG Launcher (`src/core/hardware.rs`) | `MIT` | No | Added persistent `TelemetrySampler` |
| `crates/hg-ipc` | New original Phase 1 implementation | `MIT` | No | Protocol v1 length-prefixed JSON over Windows Named Pipes |
| `crates/hg-runtime-api` | New original Phase 1 implementation | `MIT` | No | Versioned `GameRuntime` trait & state machine |
| `crates/hg-runtime-manager` | New original Phase 1 implementation | `MIT` | No | Multi-runtime supervisor & fault isolation |
| `runtimes/hg-runtime-java` | New adapter for existing HG Java Launcher | `MIT` | No | Portable classpath separator & Java discovery |
| `runtimes/hg-runtime-native` | New original Phase 1 implementation | `MIT` | No | Standalone `hg-native.exe` IPC foundation |

## Evaluated External Reference (Deferred to Phase 2+)

- **Repository:** `https://github.com/horizon-rust/horizon`
- **Audited commit:** `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711` (`2026-12-20`)
- **Action in Phase 1:** Architectural reference only. **No files copied.** Deferred items (portable SIMD, chunk store, capture format, DX12 DXC selector, WASM mod host) require explicit per-file license & redistribution review before adoption in Phase 2+.
