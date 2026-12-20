# Third-Party Notices — HG Platform

HG Platform separates its licensing cleanly at the OS process boundary and in the Cargo workspace graph:

1. **HG Launcher (`apps/hg-launcher`), Platform Crates (`crates/*`), `runtimes/hg-runtime-java`, and `runtimes/hg-native-client`:** Original Rust code licensed under the **MIT License** (`LICENSES/MIT.txt`, Copyright (c) 2026 HATTODI). None of these crates depend on or statically link any `LGPL-3.0-or-later` engine crate.
2. **HG Native Runtime (`runtimes/hg-native-bin` → `hg-native.exe`) & Engine Crates (`engines/*`):** Licensed under the **GNU Lesser General Public License v3.0 or later (`LGPL-3.0-or-later`)** (`LICENSES/LGPL-3.0.txt` and `LICENSES/GPL-3.0.txt`).

---

## Integrated Upstream Open-Source Components

Source repository: **Horizon** (`https://github.com/horizon-rust/horizon`)  
Audited commit: `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711` (`2026-12-20`)  
License: **GNU LGPL-3.0-or-later** (original copyrights retained by upstream contributors).

| HG Crate | Upstream Source Path | Integration Type | Key Modifications |
|---|---|---|---|
| `engines/hg-simd` | `crates/horizon-simd/src/*.rs` | **Adaptation** | Renamed env var override `HORIZON_SIMD` → `HG_SIMD`; renamed macro internal `__HorizonSimdKernel` → `__HgSimdKernel`; added `SimdCapabilitiesReport` / `detect_capabilities_report()`. |
| `engines/hg-chunk-store` | `crates/horizon-chunk-store/src/{lib,vfs}.rs`, `sector/{alloc,format,mod,region}.rs` | **Adaptation** | Renamed binary format magics `MCSR`/`MCSI`/`MCSC` → `HGSR`/`HGSI`/`HGSC`; updated recovery message text to HG Native Runtime; omitted uncopied fault-kit test harness. |
| `engines/hg-performance` | `crates/horizon-perf-format/src/{counters,slow,timing}.rs` | **Adaptation** | Stripped `prost`, `prost-build`, `protox`, and `flate2` protobuf codegen; added `serde` derives for IPC JSON telemetry. |

## Redistribution & LGPL-3.0-or-later Obligations

When distributing `hg-native.exe`:
1. Include verbatim copies of `LICENSES/LGPL-3.0.txt` and `LICENSES/GPL-3.0.txt`.
2. Preserve this `THIRD_PARTY_NOTICES.md` and per-file provenance headers.
3. Provide corresponding source code for `engines/*` and `runtimes/hg-native-bin` (including all modifications) via the matching tagged commit of this repository.
4. Note: `HG-Launcher-Rust.exe` does **not** link any `LGPL-3.0-or-later` crate; it spawns `hg-native.exe` as an independent executable and communicates solely over authenticated Windows Named Pipe IPC.

## Proprietary Assets Notice

HG Platform bundles **no** Minecraft game assets, classes, bytecode, shaders, or decompiled source.
