# Phase 11 — HG Scripting Engine

HG Scripting Engine (`engines/hg-scripting-engine`) provides a deterministic, capability-gated,
fuel-metered WebAssembly scripting runtime for the HG Platform under `LGPL-3.0-or-later`.

## Key Design Principles

1. **Separation of concerns:** `hg-mod-engine` manages packages, archives, integrity, and
   dependency graphs. `hg-scripting-engine` executes scripts, schedules tasks, enforces runtime
   budgets, manages isolated script storage, and handles controlled hot reload.
2. **Single WASM engine:** Reuses `ModEngine::shared_wasm_engine()` (`Arc<wasmi::Engine>`) rather
   than instantiating a second independent WebAssembly engine.
3. **Independent ABI versioning:** Exposes `hg_script_v1` (`1.0.0`, ABI code `10000`), versioned
   independently from `hg_mod_v1`.
4. **Fail-closed security:** Zero WASI imports, deny-by-default capabilities bounded by parent mod
   permissions, bounded non-blocking host imports, per-script `StoreLimits`, cooperative fuel
   metering, and secret-redacted diagnostics.
5. **No unnecessary second VM:** A text-based scripting language (e.g., Lua/Rhai) is evaluated and
   intentionally deferred behind the `ScriptRuntime` trait (see `optional-text-scripting.md`).

## Documents in This Directory

- `architecture.md` — System boundaries, crate layout, and `hg-core` subsystem wiring.
- `manifest-and-identity.md` — Strict `formatVersion = 1` script manifest and `ScriptId` rules.
- `lifecycle.md` — State machine transitions, rollback, suspension, and cleanup.
- `hg-script-v1-api.md` — Complete `hg_script_v1` host ABI and guest export signatures.
- `security-model.md` — Sandbox properties, threat mitigations, and honest limitations.
- `permissions-and-capabilities.md` — Capability tokens and parent-mod privilege bounding.
- `scheduler.md` — Bounded priority queues, fairness rotation, budgets, and failure policies.
- `events-and-storage.md` — Event bridge reuse and isolated storage/configuration.
- `hot-reload.md` — Controlled reload, pinned-resource guards, config preservation, rollback.
- `mod-engine-integration.md` — Ownership, permission inheritance, and cleanup on mod unload.
- `optional-text-scripting.md` — Evaluation justifying deferring a second scripting VM.
- `benchmarks.md` — Methodology and actual measured release-mode results.
- `limitations.md` — Known limitations and deferred future extension points.
