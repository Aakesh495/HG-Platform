# Phase 10 — HG Mod Engine: Completion Report

## Summary

- **Crate:** `engines/hg-mod-engine` (`LGPL-3.0-or-later`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`)
- **Branch:** `phase-10/hg-mod-engine` (branched from `phase-9/hg-networking-engine` @ `4986fe0`)
- **Dependencies Added:** `semver = "1.0"` (`1.0.28`, `MIT OR Apache-2.0`), `wasmi = "2.0"` (`2.0.6`, `MIT OR Apache-2.0`, `default-features = false`, `["stable", "std", "validate", "auto-dispatch", "deterministic"]`). Reuses locked `zip 9.10`, `serde`, `serde_json`, `sha2`, `hex`, `thiserror`, `tracing`.
- **Host Wiring:** `ModEngineSubsystem` mounted in `runtimes/hg-native-bin/src/main.rs` with `MemoryBudgetManager` budget (`16 MiB` soft / `32 MiB` hard) and `hg.mod.*` gauges.
- **Additive Engine Updates:** `engines/hg-resource` (optional `owner`/`protected`, `register_protected_asset`, `register_owned_asset`, `insert_owned_memory`, `owner_of`, `is_protected`, `assets_owned_by`, `check_access`, `remove_owned`, `remove_by_owner`). `engines/hg-networking` required **zero** wire changes (`HGMN` envelope rides on `MessageType::Payload`).

## Verified Capabilities

- Explicit lifecycle state machine (`Discovered → Validated → Resolved → Prepared → Loaded → Active → Unloading → Unloaded`, plus `Failed`) with rollback on failure.
- Strict `.hgmod` v1 manifest (`deny_unknown_fields`) & SemVer host compatibility validation.
- Safe archive validation/extraction (traversal, symlink/Windows reparse point, reserved device names, ADS, case-insensitive collisions, checked arithmetic, zip-bomb ratio, SHA-256, atomic staged install/rollback).
- Deterministic Kahn dependency resolver with DFS cycle-path diagnostics.
- Deny-by-default capability permissions enforced at the host API boundary.
- Per-mod isolated private storage & versioned config (atomic write, migration, `.corrupt` recovery, secret-key ban).
- Dual runtimes: zero-code `DeclarativeRuntime` and pure-Rust `wasmi` `WasmModRuntime` (fuel metering, `ResourceLimiter`, zero WASI imports, trap isolation).
- Bounded typed event dispatcher with priority order, recursion guard, error isolation, and unload cleanup.
- Scoped safe hot reload with rollback & multiplayer `HGMN` compatibility handshake.

## Non-Critical Conditions / Limitations

See [limitations.md](limitations.md) — Ed25519 manifest signing inside `hg-mod-engine`, preemptive wall-clock preemption inside blocking host calls, expanded WASM guest ABI for storage/network, deep graphics/audio/world mutation hooks, and Phase 9's existing LAN-only unencrypted TCP/UDP & live QUIC E2E cert test deferrals.
