# Known Limitations (Phase 10.1)

Honest inventory of what is **not** implemented or carries documented constraints:

1. **Cryptographic package signing deferred:** `.hgmod` manifests verify SHA-256 per-file digests (integrity only, **not** publisher authentication). Ed25519 signature verification is not yet wired inside `hg-mod-engine`. `ModEngineConfig::allow_unsigned_local` now **defaults to `false` (fail-closed)** and is enforced across every package ingestion and registration entry point.
2. **Cooperative fuel vs. preemptive wall-clock timeout:** `wasmi 2.0.6` provides deterministic bytecode fuel metering (`wasm_fuel_per_call` capped at `100,000,000`) and `ResourceLimiter`, not Wasmtime-style epoch interruption inside a blocking host call. Host imports must remain strictly bounded and non-blocking.
3. **Restricted guest ABI:** Current `hg_mod_v1` exposes `hg_get_tick`, `hg_has_capability`, and `hg_log`. Guest-side storage read/write and custom network send imports are enforced at the Rust `ModPermissions`/`ModStorage`/`networking` boundary and not yet marshaled as linear-memory WASM imports.
4. **Deferred engine integrations:** `hg-graphics` is headless-only, `hg-audio` `cpal-backend` outputs silence in its pull closure, and `hg-world` has minimal voxel APIs. Deep rendering, audio DSP, worldgen, and ECS mutation host imports remain future extension points.
5. **`ResourceRegistry` wiring inside `hg-native-bin`:** Because `hg-core::Subsystem` callbacks do not receive simultaneous `&mut` borrows to sibling subsystems, `ModEngineSubsystem` runs `activate_all(None)` / `shutdown_all(None)`. Hosts requiring live mod-asset registration coordinate directly via `ModEngine::activate_all(Some(&mut reg))` / `shutdown_all(Some(&mut reg))`.
6. **Phase 9 networking limits:** Unencrypted TCP/UDP helpers in `hg-networking` are LAN/loopback only; live encrypted QUIC loopback E2E test remains deferred.
7. **Logical memory accounting:** `hg-core::MemoryBudgetManager` tracks reported estimates, not OS process RSS via `#[global_allocator]`. (WASM linear memory itself *is* hard-capped by `wasmi::StoreLimitsBuilder`.)
8. **Hot reload scope:** Stateful/non-`hotReloadable` mods, pinned resources, and runtime-kind changes require a controlled restart.
9. **Side channels:** Shared-process WASM execution does not eliminate CPU/cache timing side channels.
