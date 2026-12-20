# HG Platform — License Inventory (Phase 1)

## Workspace License Matrix

| Layer | Crates | License |
|---|---|---|
| **HG Launcher & Platform** | `apps/hg-launcher`, `crates/hg-*`, `runtimes/hg-runtime-java` | **`MIT`** (`LICENSES/MIT.txt`) |
| **HG Engine Foundations** | `engines/hg-simd`, `engines/hg-chunk-store`, `engines/hg-performance` | **`LGPL-3.0-or-later`** (`LICENSES/LGPL-3.0.txt`, `LICENSES/GPL-3.0.txt`) |
| **HG Native Runtime Binary** | `runtimes/hg-runtime-native` (`hg-native.exe`) | **`LGPL-3.0-or-later`** (links `engines/hg-*`) |

## Key Direct Third-Party Crates (`Cargo.toml`)

| Crate | Used By | License Class | Status |
|---|---|---|---|
| `eframe` / `egui` / `egui_extras` | `hg-launcher` | `MIT OR Apache-2.0` | Approved |
| `tokio` | Platform + `hg-ipc` + runtimes | `MIT` | Approved |
| `async-trait` | `hg-runtime-*` | `MIT OR Apache-2.0` | Approved |
| `xxhash-rust` (`xxh3`) | `hg-chunk-store` | `BSL-1.0` | Approved |
| `reqwest` (`rustls-tls`) | `hg-network`, `hg-launcher` | `MIT OR Apache-2.0` | Approved |
| `serde` / `serde_json` | Workspace | `MIT OR Apache-2.0` | Approved |
| `rusqlite` (`bundled`) | `hg-launcher` | `MIT` (SQLite: Public Domain) | Approved |
| `sysinfo` | `hg-hardware` | `MIT` | Approved |
| `tracing` / `tracing-subscriber` | `hg-logging` | `MIT` | Approved |
| `anyhow` / `thiserror` | Workspace | `MIT OR Apache-2.0` | Approved |
| `image` / `zip` / `flate2` | `hg-security`, `hg-launcher` | `MIT` / `Apache-2.0` | Approved |
| `aes-gcm` / `sha1` / `sha2` / `md-5` / `hex` / `base64` / `rand` | `hg-security`, `hg-launcher` | `MIT OR Apache-2.0` | Approved |
| `windows-sys` / `winreg` | `hg-security`, `hg-hardware`, `hg-launcher` | `MIT OR Apache-2.0` / `MIT` | Approved |

## Unapproved / Deferred Components

| Component | License | Status |
|---|---|---|
| `dxcompiler.dll` (Microsoft DXC) | Microsoft Software License Terms + LLVM/NCSA | Deferred — requires legal review |
| `kemar.mhr` HRTF dataset | `LGPL-2.0-or-later` + citation | Deferred to Audio Engine phase |
| Historical removed GPL/derived ports | `GPL-2.0` / `LGPL-3.0` | Permanently excluded |
