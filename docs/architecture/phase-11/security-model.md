# Runtime Security Model

## Implemented Controls

- **Single shared `wasmi::Engine`** reused from `hg-mod-engine` (`consume_fuel(true)`).
- **Zero WASI imports:** `WasmScriptRuntime::prepare` rejects any import outside `hg_script_v1`
  (blocks `wasi_snapshot_preview1`, `env`, `hg_mod_v1`, and arbitrary host modules).
- **Per-script isolation:** Each script receives a dedicated `wasmi::Store` with `StoreLimits`
  capping linear memory bytes (`8 MiB` default, `64 MiB` hard ceiling), table elements (`1024`
  default), memories (`1`), instances (`1`), and tables (`2`).
- **Trap & fuel isolation:** `OutOfFuel` and `StackOverflow` traps are caught, counted, and
  isolated inside `ScriptError`.
- **Bounded, non-blocking host imports:** All `hg_script_v1` host calls operate purely in memory
  with strict pointer, length, UTF-8, rate, and quota validation.
- **No unsafe code:** `#![forbid(unsafe_code)]` across the entire crate.

## Honest Limitations

- Cooperative fuel metering in `wasmi` cannot preempt blocking host calls. All host imports must
  remain strictly non-blocking and bounded.
- Shared-process WebAssembly execution does **not** eliminate timing side channels.
- Memory metrics are logical linear-memory estimates, not OS-enforced RSS limits.
