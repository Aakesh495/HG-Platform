# HG Platform — License Inventory (Phase 1.1)

## Workspace License Matrix (15 Members)

| Layer | Crates | Edition | License | Notes |
|---|---|---|---|---|
| **HG Launcher Shell** | `apps/hg-launcher` (`HG-Launcher-Rust.exe`) | `2021` | `MIT` | Zero dependency on `engines/*` (neither linked nor in Cargo lock graph via `hg-native-client`) |
| **HG Platform Crates** | `crates/hg-platform-core`, `hg-security`, `hg-logging`, `hg-network`, `hg-hardware`, `hg-ipc`, `hg-runtime-api`, `hg-runtime-manager` | `2021` | `MIT` | Original HG code |
| **HG Java Runtime Adapter** | `runtimes/hg-runtime-java` | `2021` | `MIT` | Original HG code |
| **HG Native Client Adapter** | `runtimes/hg-native-client` | `2021` | `MIT` | IPC client + Windows Job Object supervisor only; **zero** `engines/*` dependencies |
| **HG Engine Foundations** | `engines/hg-simd`, `engines/hg-chunk-store`, `engines/hg-performance` | `2024` / `2024` / `2021` | `LGPL-3.0-or-later` | Selectively adapted from upstream `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711` |
| **HG Native Runtime Binary** | `runtimes/hg-native-bin` (`hg-native.exe`) | `2021` | **`LGPL-3.0-or-later`** | Standalone process linking the three `LGPL-3.0-or-later` engine crates |

## Direct Third-Party Crates Added in Phase 1.1

| Crate | Used By | License | Status |
|---|---|---|---|
| `subtle` (`2.6.1`) | `hg-ipc` | `BSD-3-Clause` | Approved (constant-time token comparison) |
| `rand` (`0.8`) | `hg-ipc` (already in workspace) | `MIT OR Apache-2.0` | Approved (`OsRng` CSPRNG) |
| `rusqlite` (`backup` feature) | `hg-launcher` (already in workspace) | `MIT` (SQLite: Public Domain) | Approved (WAL-consistent online backup) |
| `windows-sys` (`Win32_Security*`, `Win32_System_JobObjects`, `Win32_System_Pipes`, etc.) | `hg-ipc`, `hg-native-client` | `MIT OR Apache-2.0` | Approved |

## Unapproved / Deferred Components

| Component | License | Status |
|---|---|---|
| `dxcompiler.dll` | Microsoft Software License Terms + LLVM/NCSA | Deferred — requires legal review |
| `kemar.mhr` HRTF dataset | `LGPL-2.0-or-later` + citation | Deferred to Audio Engine phase |
| Historical removed GPL/derived ports | `GPL-2.0` / `LGPL-3.0` | Permanently excluded |
