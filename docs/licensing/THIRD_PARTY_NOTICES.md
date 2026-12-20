# Third-Party Notices — HG Platform

HG Platform separates its licensing cleanly at the OS process boundary:

1. **HG Launcher (`apps/hg-launcher`) & Platform Crates (`crates/*`):** Original Rust code licensed under the **MIT License** (`LICENSES/MIT.txt`, Copyright (c) 2026 HATTODI).
2. **HG Native Runtime (`hg-native.exe`) & Engine Crates (`engines/*`):** Includes selectively adapted open-source code under the **GNU Lesser General Public License v3.0 or later (`LGPL-3.0-or-later`)** (`LICENSES/LGPL-3.0.txt` and `LICENSES/GPL-3.0.txt`).

---

## Integrated Upstream Open-Source Components

Source repository: **Horizon** (`https://github.com/horizon-rust/horizon`)
Audited commit: `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711` (`2026-12-20`)
License: **GNU LGPL-3.0-or-later** (original copyrights retained by Horizon contributors).

| HG Crate | Upstream Source Path | Integration Type | Key Modifications |
|---|---|---|---|
| `engines/hg-simd` | `crates/horizon-simd/src/*.rs` | **Adaptation** | Renamed env var override `HORIZON_SIMD` → `HG_SIMD`; renamed macro internal `__HorizonSimdKernel` → `__HgSimdKernel`; added `SimdCapabilitiesReport` / `detect_capabilities_report()`. Zero external dependencies retained. |
| `engines/hg-chunk-store` | `crates/horizon-chunk-store/src/{lib,vfs}.rs`, `sector/{alloc,format,mod,region}.rs` | **Adaptation** | Renamed binary format magics `MCSR`/`MCSI`/`MCSC` → `HGSR`/`HGSI`/`HGSC`; updated recovery message text to HG Native Runtime; excluded uncopied fault-injection test harness modules. Single dependency (`xxhash-rust`). |
| `engines/hg-performance` | `crates/horizon-perf-format/src/{counters,slow,timing}.rs` | **Adaptation** | Removed `prost`, `prost-build`, `protox`, and `flate2` protobuf codegen; added `serde` derives for direct IPC JSON transport; retained exact tail-mean timing math, atomic counter/gauge registry, and bounded slow-event ring. |

### Redistribution & LGPL-3.0-or-later Obligations

When distributing `hg-native.exe` (or any binary linking `engines/hg-*`):

1. Include verbatim copies of `LICENSES/LGPL-3.0.txt` and `LICENSES/GPL-3.0.txt`.
2. Preserve this `THIRD_PARTY_NOTICES.md` and all per-file provenance headers.
3. Provide corresponding source code for the LGPL-covered crates and modifications (available via the matching tagged commit of this repository).
4. Note: `apps/hg-launcher` (`HG-Launcher-Rust.exe`) does **not** statically link any LGPL-3.0-or-later crate; it communicates solely with `hg-native.exe` over local Windows Named Pipe IPC.

## Direct crates.io Dependencies

See `Cargo.lock` and `docs/licensing/LICENSE_INVENTORY.md`.

## Proprietary Assets Notice

HG Platform bundles **no** Minecraft game assets, classes, bytecode, shaders, or decompiled source.
