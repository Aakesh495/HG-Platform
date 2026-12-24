# Pure-Rust WASM Runtime (`wasmi 2.0.6`)

Implemented in `engines/hg-mod-engine/src/runtime/wasm.rs` behind feature `wasm-runtime` (enabled by default; disable with `--no-default-features` for declarative-only builds).

## Feature Selection

```toml
wasmi = { version = "2.0", default-features = false, features = ["stable", "std", "validate", "auto-dispatch", "deterministic"], optional = true }
```

- Pure Rust, `MIT OR Apache-2.0`, MSRV `1.86.0` (compatible with workspace MSRV `1.89.0`).
- `wat`, `wast`, and `memory64` are excluded to minimize dependency surface and compile time.
- `deterministic` is enabled for predictable execution semantics.

## Sandbox Controls

- **Shared `wasmi::Engine`** configured with `consume_fuel(true)`.
- **Per-mod `wasmi::Store`** with `StoreLimitsBuilder` implementing `ResourceLimiter`:
  - Default `wasm_max_memory_bytes`: `16 MiB`
  - Default `wasm_max_table_elements`: `1,024`
  - `memories = 1`, `instances = 1`, `tables = 2`
- **Strict import allowlist:** Every WASM import outside `hg_mod_v1` is rejected before instantiation (blocks `wasi_snapshot_preview1::*`, `env::*`, etc.).
- **Fuel metering:** Every call receives `wasm_fuel_per_call` (default `1,000,000`); exhaustion traps cleanly as `ModError::OutOfFuel`.
- **Trap isolation:** Traps and errors increment `trap_count` and return `ModError::Runtime` without crashing the host or sibling mods.

## `hg_mod_v1` Host API

| Import | Signature | Capability Check | Behavior |
|---|---|---|---|
| `hg_get_tick` | `() -> i64` | `HostQuery` | Returns current simulation tick |
| `hg_has_capability` | `(i32) -> i32` | None (read-only introspection) | Returns `1` if granted, `0` otherwise |
| `hg_log` | `(ptr: i32, len: i32) -> i32` | `Log` | Reads bounded UTF-8 (`<= 512 B`), strips control chars, enforces `log_budget` |

## Optional Guest Exports

- `hg_init() -> i32` (`0` = success; non-zero fails activation cleanly)
- `hg_on_event(event_code: i32) -> i32`
- `hg_shutdown()`

## Honest Limitations

- `wasmi` uses **cooperative fuel metering**, not preemptive epoch/OS-thread interruption inside a blocking host call. Host imports must stay strictly non-blocking and bounded.
- Does not eliminate shared-process CPU/cache timing side channels.
