# HG Platform — Licensing & Compliance (Phase 1.1)

> **Disclaimer:** Technical compliance documentation, not formal legal advice. Obtain legal counsel review before commercial distribution.

## 1. Workspace Separation

In Phase 1.1, `runtimes/hg-runtime-native` (which previously declared `MIT` while linking three `LGPL-3.0-or-later` crates) was split into two distinct Cargo packages:

| Crate | Path | License | Dependencies on `engines/*` | Output |
|---|---|---|---|---|
| `hg-native-client` | `runtimes/hg-native-client` | `MIT` | **None** | Library consumed by `apps/hg-launcher` |
| `hg-native-bin` | `runtimes/hg-native-bin` | **`LGPL-3.0-or-later`** | `hg-simd`, `hg-chunk-store`, `hg-performance` | Standalone `hg-native.exe` |

This aligns Cargo manifest metadata with actual linkage and completely removes `LGPL-3.0-or-later` crates from `HG-Launcher-Rust.exe`'s dependency graph and lock resolution.

## 2. Static Linking & LGPL-3.0-or-later Distribution Obligations

Because `hg-native.exe` statically links `hg-simd`, `hg-chunk-store`, and `hg-performance` (all `LGPL-3.0-or-later`), distributing `hg-native.exe` triggers LGPL v3 §4 (Combined Works):
1. Bundle verbatim `LICENSES/LGPL-3.0.txt` and `LICENSES/GPL-3.0.txt`.
2. Preserve `docs/licensing/THIRD_PARTY_NOTICES.md` and per-file provenance headers.
3. Offer/provide corresponding source code (matching tagged commit) including all modifications (`HG_SIMD`, `__HgSimdKernel`, `HGSR`/`HGSI`/`HGSC` magics, stripped protobuf codegen, `serde` telemetry).
4. Ensure users can modify and rebuild `hg-native.exe` from the provided source code.

## 3. Items Flagged for Legal Review

- Distribution terms if packaging `HG-Launcher-Rust.exe` and `hg-native.exe` inside a single installer (separate process execution via documented IPC).
- `dxcompiler.dll` (deferred; excluded from workspace).
- `kemar.mhr` HRTF dataset (deferred; excluded from workspace).
