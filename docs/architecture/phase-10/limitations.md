# Known Limitations (Phase 10)

Honest inventory of what is **not** implemented or carries documented constraints:

1. **Cryptographic package signing:** `.hgmod` manifests verify SHA-256 per-file digests against the manifest, but Ed25519 signature verification of the manifest itself is not yet wired inside `hg-mod-engine` (reusing `hg-security::manifest` pattern via host/shared verifier is deferred).
2. **Cooperative fuel vs. preemptive wall-clock timeout:** `wasmi 2.0.6` provides deterministic bytecode fuel metering and `ResourceLimiter`, not Wasmtime-style epoch interruption inside a blocking host call.
3. **Graphics / Audio / World / Physics / Entity mod APIs:** `hg-graphics` is headless-only, `hg-audio` `cpal-backend` outputs silence in its pull closure, and `hg-world` has minimal voxel APIs. Deep rendering, audio DSP, worldgen, and ECS mutation host imports are deferred as future extension points.
4. **Expanded WASM host ABI:** Current `hg_mod_v1` exposes `hg_get_tick`, `hg_has_capability`, and `hg_log`. Guest-side storage read/write and custom network send imports are enforced at the Rust `ModPermissions`/`ModStorage`/`networking` boundary but not yet marshaled as linear-memory WASM imports.
5. **Networking security:** Unencrypted TCP/UDP helpers in `hg-networking` are LAN/loopback only; live encrypted QUIC loopback E2E test remains a Phase 9 deferred condition.
6. **Logical memory accounting:** `hg-core::MemoryBudgetManager` tracks reported estimates, not OS process RSS via `#[global_allocator]`.
7. **Hot reload scope:** Stateful/non-`hotReloadable` mods, pinned resources, and runtime-kind changes require a controlled restart.
8. **Side channels:** Shared-process WASM execution does not eliminate CPU/cache timing side channels.
