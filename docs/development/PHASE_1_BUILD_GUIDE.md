# HG Platform — Phase 1 Build Guide

## Prerequisites

- **Rust Toolchain:** `rustc >= 1.80` (verified on `rustc 1.100.1`, `stable-x86_64-pc-windows-gnu`).
- **Platform:** Windows 10/11 (x64) for Windows Named Pipe IPC and DPAPI encryption.

## Workspace Commands

```powershell
# Format check
cargo fmt --check

# Type-check all 11 crates
cargo check --workspace

# Run all workspace unit & integration tests
cargo test --workspace

# Strict lint check (warnings denied)
cargo clippy --workspace --all-targets -- -D warnings

# Optimized release build (produces HG-Launcher-Rust.exe and hg-native.exe)
cargo build --release --workspace
```

## Output Binaries

After `cargo build --release --workspace`:

- `target\release\HG-Launcher-Rust.exe` — HG Launcher desktop shell.
- `target\release\hg-native.exe` — Standalone HG Native Runtime executable.

Place `hg-native.exe` next to `HG-Launcher-Rust.exe` (or configure `nativeRuntimeExe` in `<data_dir>\platform\platform-config.json`) so HG Launcher discovers and launches it automatically under the **Runtimes** tab.

## Toolchain Note

- On `stable-x86_64-pc-windows-gnu`, `build.rs` emits a non-fatal warning (`winres compile failed: program not found`) when `windres` is unavailable.
- Future native rendering phases targeting DirectX 12 DXC packaging and segment heap manifests should verify `x86_64-pc-windows-msvc` + Windows SDK availability.
