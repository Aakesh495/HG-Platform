# HG Platform — License Inventory (Phase 1)

## Workspace License

- All 11 Phase 1 workspace crates: **`MIT`** (`Copyright (c) 2026 HATTODI`).

## Key Direct Third-Party Crates (`Cargo.toml`)

| Crate | Purpose | License Class | Status |
|---|---|---|---|
| `eframe` / `egui` / `egui_extras` | Desktop launcher GUI | `MIT OR Apache-2.0` | Approved |
| `tokio` | Async runtime & Windows Named Pipes | `MIT` | Approved |
| `async-trait` | Async trait support | `MIT OR Apache-2.0` | Approved |
| `rayon` | Parallel compute | `MIT OR Apache-2.0` | Approved |
| `reqwest` | HTTP client (`rustls-tls`) | `MIT OR Apache-2.0` | Approved |
| `serde` / `serde_json` | Serialization | `MIT OR Apache-2.0` | Approved |
| `rusqlite` (`bundled`) | Embedded SQLite database | `MIT` (SQLite: Public Domain) | Approved |
| `sysinfo` | CPU/RAM/process telemetry | `MIT` | Approved |
| `tracing` / `tracing-subscriber` | Structured diagnostics | `MIT` | Approved |
| `anyhow` / `thiserror` | Error handling | `MIT OR Apache-2.0` | Approved |
| `image` / `zip` / `flate2` | Imaging & compression | `MIT` / `Apache-2.0` | Approved |
| `aes-gcm` / `sha1` / `sha2` / `md-5` / `hex` / `base64` / `rand` | Cryptography & hashing | `MIT OR Apache-2.0` | Approved |
| `windows-sys` / `winreg` | Win32 APIs (DPAPI, Registry) | `MIT OR Apache-2.0` / `MIT` | Approved |
| `rfd` / `open` / `walkdir` / `regex` / `uuid` / `chrono` / `url` / `dirs` | Utilities & dialogs | `MIT` / `Apache-2.0` / `Unlicense` | Approved |

## Unapproved / Deferred Components (Not Included in Phase 1)

| Component | License | Reason Not Included in Phase 1 |
|---|---|---|
| Upstream `LGPL-3.0-or-later` voxel engine crates | `LGPL-3.0-or-later` | Deferred to Phase 2+ isolated native runtime workspace |
| `dxcompiler.dll` (Microsoft DXC) | Microsoft Software License Terms + LLVM/NCSA | Distributor indemnification terms — requires legal review before bundling |
| `kemar.mhr` HRTF dataset | `LGPL-2.0-or-later` + citation | Deferred until Audio Engine phase & legal review |
| Historical removed GPL/derived ports | `GPL-2.0` / `LGPL-3.0` | **Permanently excluded** |
