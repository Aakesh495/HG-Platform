# Optional Text Scripting Frontend Evaluation

Phase 11 evaluated whether adding an embedded text scripting VM (e.g., Lua via `mlua` or Rhai)
is justified alongside the pure-Rust `wasmi` WASM runtime.

| Criterion | WASM (`wasmi 2.0.6`, existing) | Lua (`mlua`) / Rhai |
| --- | --- | --- |
| Integration cost | Reuses shared Phase 10 `wasmi::Engine` | Adds new dependency tree, FFI/VM wrapper, ABI bridge |
| Binary size | Zero incremental VM overhead | Significant increase (especially Lua C runtime or Rhai AST engine) |
| Security model | Zero WASI, strict `StoreLimits`, fuel metering, `#![forbid(unsafe_code)]` | Separate sandbox hardening & audit surface; Lua FFI requires `unsafe` |
| API consistency | Unified `hg_script_v1` binary ABI | Dual ABI semantics, type conversions, and fuel/op-count mismatch |
| Maintenance burden | Single runtime & toolchain | Two runtimes to patch, audit (`cargo-audit`), and verify on MSRV 1.89 |
| Performance | Deterministic bytecode execution | Fast for small snippets, higher glue overhead for dual-VM maintenance |

**Decision:** **Deferred.** No second scripting VM is added in Phase 11. The execution layer is
isolated behind the `ScriptRuntime` trait so an optional backend can be added behind a Cargo
feature flag in a future phase without altering the scheduler, permissions, storage, or event
bridge.
