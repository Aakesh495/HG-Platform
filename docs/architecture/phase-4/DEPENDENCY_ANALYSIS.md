# HG Platform — Phase 4 Dependency Analysis

## 1. Guiding Policy
- **Zero dependency bloat:** Do not add a new crate when an existing workspace crate or small pure-Rust module suffices.
- **License safety:** All MIT crates (`apps/hg-launcher`, `crates/*`, `runtimes/hg-native-client`) must use permissive licenses allowed by `deny.toml` (`MIT`, `Apache-2.0`, `BSD-*`, `ISC`, `MPL-2.0`, `Zlib`, `Unicode-*`, etc.) and **never** pull in LGPL engine crates.
- **MSRV 1.89.0 & CI compliance:** Every new or upgraded crate must compile under Rust `1.89.0` on Windows and pass `cargo-audit` and `cargo-deny`.

## 2. Existing Workspace Dependencies (Already Present — Reuse First)

| Crate | Version (`Cargo.toml`) | Role in Phase 4 | License / Notes |
|---|---|---|---|
| `eframe` / `egui` / `egui_extras` | `0.29` | Desktop UI, charts, library/mod/update views | MIT / Apache-2.0; `accesskit` intentionally disabled on 0.29 due to Linux `zbus_xml`/`quick-xml` 0.30.0 CVEs (revisit on future `eframe` upgrade) |
| `tokio` | `1.41` | Bounded async orchestration, timeouts, `Semaphore`, `spawn_blocking` | MIT |
| `reqwest` | `0.12` (`rustls-tls`) | HTTPS manifest fetch, Modrinth/CurseForge APIs | MIT / Apache-2.0 |
| `rusqlite` | `0.44` (`bundled`, `backup`) | SQLite WAL DB, online backup, new `games` / `mod_profiles` tables | MIT |
| `sysinfo` | `0.32` | Live CPU %, RAM, process list in `hg-hardware` | MIT |
| `ring` | `0.17` | Ed25519 manifest signature verification (`hg-security::manifest`) | `MIT AND ISC AND OpenSSL` (already clarified in `deny.toml`) |
| `sha1`, `sha2`, `hex`, `base64` | `0.10` / `0.4` / `0.22` | Mod hash checks, manifest digests, signature decoding | MIT / Apache-2.0 |
| `zip` | `9.10` (`deflate`) | `.mrpack` import/export, backup snapshots & restore | MIT |
| `windows-sys` | `0.59` | Windows DPAPI, Named Pipes, Job Objects, optional PDH/DXGI features | MIT / Apache-2.0 |
| `winreg` | `0.52` | Read-only Windows registry discovery if opted in | MIT |
| `rfd` / `open` / `walkdir` / `regex` | `0.15` / `5.3` / `2.5` / `1.11` | File pickers, folder open, bounded directory walks | MIT / Unlicense |
| `serde` / `serde_json` / `thiserror` / `anyhow` | `1.0` / `2.0` / `1.0` | Serialization & error handling | MIT / Apache-2.0 |
| `image` | `0.25` | Artwork/icon thumbnail decoding | MIT / Apache-2.0 |

## 3. Potential New Dependencies (Evaluated — Most **Not** Needed)

| Candidate | Needed? | Proposed Phase | Reason / Alternative | License & Risk Notes |
|---|---|---|---|---|
| Additional `windows-sys` features (e.g., `Win32_System_Performance` for PDH) | **Optional** | Phase 4.5 | Enables native Windows GPU utilization % without adding a new crate! Alternative: keep GPU % `UNSUPPORTED`. | Zero new crates; introduces narrowly scoped `unsafe` FFI isolated strictly in `crates/hg-hardware` (requires safety comments + fallback). |
| `egui_plot` | **Avoid for MVP** | Phase 4.5 | Simple CPU/RAM/tick sparklines can be drawn directly with `egui::Painter` (already used in `ui/performance.rs` and `ui/components.rs`). Revisit only if zoom/pan multi-axis plots become mandatory. | Would add extra `egui`-version-locked crate; verify `0.29` compatibility if ever added. |
| `semver` crate | **Not Needed** | Phase 4.7 | `hg-security::manifest::parse_strict_semver` already parses strict `MAJOR.MINOR.PATCH` tuples cleanly with zero extra crates. | Avoids redundant crate. |
| `keyvalues-parser` / Steam VDF crate | **Not Needed** | Phase 4.2 | Steam `libraryfolders.vdf` and `appmanifest_*.acf` use a tiny key-value syntax (~60 lines of safe bounded pure-Rust parser with fuzz/unit tests). | Avoids unmaintained tiny third-party parsers. |
| `eframe` 0.30+ upgrade (to re-enable `accesskit`) | **Defer / Separate Task** | Post-4.6 or Phase 5 | Re-enables OS screen reader support while avoiding the 0.29 Linux `quick-xml` CVE. High UI API churn risk — do NOT bundle inside unrelated feature milestones. | Requires full UI tour visual regression check & `cargo-audit` verification. |
| `self-replace` / `self_update` | **Avoid for MVP** | Phase 4.7+ | Phase 4.7 delivers dry-run check + verified staging; bundling an auto-updater crate before signing keys exist violates our fail-closed rule and increases attack surface. | Review license/security carefully if ever adopted later. |
| `presentmon` / ETW crates | **Avoid** | Future | Third-party game FPS hooking requires elevated permissions / ETW complexity. Out of scope for Phase 4 MVP. | High maintenance & Windows-permission risk. |

## 4. Build & Maintenance Impact Summary
- **Recommended Phase 4 net new external crates:** **0** for Phases 4.1–4.4 and 4.6–4.7; at most **0** new crates + optional `windows-sys` feature flags in Phase 4.5.
- **Keep `Cargo.lock` churn minimal** so `MSRV 1.89.0`, `cargo-audit`, and `cargo-deny` stay fast and predictable.
