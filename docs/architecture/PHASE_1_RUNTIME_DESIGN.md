# HG Platform — Phase 1 Runtime Design

## `GameRuntime` Contract (`hg-runtime-api`)

Every managed runtime implements the asynchronous `GameRuntime` trait (`RUNTIME_API_VERSION = 1`):

- `runtime_id(&self) -> &str`
- `runtime_name(&self) -> &str`
- `runtime_version(&self) -> String`
- `kind(&self) -> RuntimeKind` (`Java` | `Native`)
- `capabilities(&self) -> RuntimeCapabilities`
- `detect(&self) -> RuntimeResult<RuntimeDetection>`
- `prepare(&self) -> RuntimeResult<()>`
- `launch(&self, ctx: &RuntimeLaunchContext) -> RuntimeResult<u32>`
- `shutdown(&self) -> RuntimeResult<()>`
- `status(&self) -> RuntimeState`
- `health(&self) -> RuntimeResult<RuntimeHealth>`
- `drain_logs(&self) -> Vec<String>`

## Explicit State Machine

```text
NotInstalled ──► Preparing ──► Installed ──► Starting ──► Running ──► Stopping ──► Stopped
      │              │              │            │           │            │
      └──────────────┴──────────────┴────────────┴───────────┴────────────┴──► Failed
```

Illegal transitions (for example, `NotInstalled -> Running` or `Installed -> Stopping`) return `RuntimeError::InvalidTransition`.

## Central Supervisor (`hg-runtime-manager`)

`RuntimeManager` provides:

- Multi-runtime registration (`Arc<dyn GameRuntime>`).
- Independent discovery (`discover_all`, `detect_one`).
- Guarded launch/stop lifecycle preventing duplicate concurrent launches.
- Crash detection via `status()` and `health()` polling.
- Bounded per-runtime log ring buffers (`MemoryLogStore`, redacted automatically).
- Full fault isolation between registered runtimes.

## Runtime Implementations

### Minecraft Java Runtime (`hg-runtime-java`)
- Wraps managed and system Java discovery (`javaw.exe` / `java`).
- Exposes portable `classpath_separator()` (`;` on Windows, `:` on POSIX).
- Mirrors live Minecraft process state (`Running` / `Stopped` / `Failed`) reported by HG Launcher's verified profile/auth/modloader pipeline.

### HG Native Runtime (`hg-runtime-native`)
- Standalone executable **`hg-native.exe`** with zero Java dependencies.
- Parses `--pipe`, `--data-dir`, and `--version`.
- Hosts a local-only Windows Named Pipe server (`\\.\pipe\hg-native-<session>`).
- Executes `HELLO` → `INITIALIZE` → `START` handshake on launch, responds to `HEARTBEAT` / `GET_STATUS` / `GET_RUNTIME_INFO`, and exits cleanly on `STOP` → `SHUTDOWN`.
- Writes redacted structured logs to `<data_dir>/logs/hg-native.log` (5 MiB rotation).
