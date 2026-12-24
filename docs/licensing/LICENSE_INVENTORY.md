# HG Platform — License Inventory (Updated Phase 12)

## Workspace License Matrix (26 Members)

Verified directly from `cargo metadata --format-version 1 --locked`:

| Layer | Crates | Edition | License | Notes |
|---|---|---|---|---|
| **HG Launcher Shell** | `apps/hg-launcher` (`HG-Launcher-Rust.exe`) | `2021` | `MIT` | Zero dependency on `engines/*` (verified via `cargo tree`) |
| **HG Platform Crates** | `crates/hg-platform-core`, `hg-security`, `hg-logging`, `hg-network`, `hg-hardware`, `hg-ipc`, `hg-runtime-api`, `hg-runtime-manager` | `2021` | `MIT` | Original HG code |
| **HG Java Runtime Adapter** | `runtimes/hg-runtime-java` | `2021` | `MIT` | Original HG code |
| **HG Native Client Adapter** | `runtimes/hg-native-client` | `2021` | `MIT` | IPC client + Windows Job Object supervisor only; **zero** `engines/*` dependencies |
| **HG Engine Foundations (Adapted)** | `engines/hg-simd`, `engines/hg-chunk-store`, `engines/hg-performance` | `2024` / `2024` / `2021` | `LGPL-3.0-or-later` | Selectively adapted from Horizon commit `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711` |
| **HG Engine Subsystems (Phases 2–12)** | `engines/hg-core`, `hg-entity`, `hg-physics`, `hg-graphics`, `hg-world`, `hg-resource`, `hg-audio`, `hg-networking`, `hg-mod-engine`, `hg-scripting-engine`, `hg-gameplay-engine` | `2021` | `LGPL-3.0-or-later` | Original HG engine crates (`#![forbid(unsafe_code)]`) |
| **HG Native Runtime Binary** | `runtimes/hg-native-bin` (`hg-native.exe`) | `2021` | **`LGPL-3.0-or-later`** | Standalone process linking the `LGPL-3.0-or-later` engine crates |

## Direct & Key Transitive Third-Party Crates (Verified via `cargo metadata`)

| Crate | Version | Used By | License | Status |
|---|---|---|---|---|
| `subtle` | `2.6.1` | `hg-ipc`, `hg-networking` | `BSD-3-Clause` | Approved (CI `cargo-deny` passed) |
| `ring` | `0.17.14` | `hg-security`, `hg-networking` | `Apache-2.0 AND ISC` | Approved (`deny.toml` clarification applied; CI passed) |
| `rtrb` | `0.3.6` | `hg-audio` | `MIT OR Apache-2.0` | Approved (CI passed) |
| `quinn` | `0.11.12` | `hg-networking` (`--features quinn-quic`) | `MIT OR Apache-2.0` | Optional feature (CI passed) |
| `rustls` | `0.23.47` | `hg-networking` (`--features quinn-quic`), `reqwest` | `Apache-2.0 OR ISC OR MIT` | Approved (CI passed) |
| `zip` | `9.10.0` | `hg-launcher`, `hg-mod-engine` | `MIT` | Approved (CI passed) |
| `semver` | `1.0.28` | `hg-mod-engine`, `hg-scripting-engine` | `MIT OR Apache-2.0` | Approved (CI passed) |
| `wasmi` | `2.0.6` | `hg-mod-engine`, `hg-scripting-engine` (`wasm-runtime`) | `MIT/Apache-2.0` | Approved (trimmed features, no `wat`/`memory64`; CI passed) |
| `wasmi_core` | `2.0.6` | transitive (`wasmi`) | `MIT/Apache-2.0` | Approved (CI passed) |
| `wasmi_ir` | `2.0.6` | transitive (`wasmi`) | `MIT/Apache-2.0` | Approved (CI passed) |
| `wasmi_collections` | `2.0.6` | transitive (`wasmi`) | `MIT/Apache-2.0` | Approved (CI passed) |
| `wasmparser` | `0.228.0` | transitive (`wasmi`) | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | Approved (CI passed) |
| `libm` | `0.2.16` | transitive (`wasmi_core`) | `MIT` | Approved (CI passed) |
| `spin` | `0.9.9` | transitive (`wasmi`) | `MIT` | Approved (CI passed) |
| `cpal` *(optional)* | `0.18` (`Cargo.toml`) | `hg-audio` (`--features cpal-backend`) | **Verify before enabling in release** (not in default resolved lock graph) | Optional feature |

## Legal Review Note

Automated `cargo-deny` and `cargo-audit` verify declared SPDX expressions and known advisories only. Final redistribution, static/dynamic relinking, and source-availability obligations under `LGPL-3.0-or-later` must be reviewed by qualified legal counsel before public binary distribution.

## Unapproved / Deferred Components

| Component | License | Status |
|---|---|---|
| `dxcompiler.dll` | Microsoft Software License Terms + LLVM/NCSA | Deferred — requires legal review |
| `kemar.mhr` HRTF dataset | `LGPL-2.0-or-later` + citation | Deferred |
| Historical removed GPL/derived ports | `GPL-2.0` / `LGPL-3.0` | Permanently excluded |
