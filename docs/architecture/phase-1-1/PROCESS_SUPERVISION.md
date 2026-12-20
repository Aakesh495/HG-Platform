# HG Platform — Process Supervision & Resource Cleanup (Phase 1.1)

## 1. Windows Job Object Ownership (`runtimes/hg-native-client/src/lib.rs`)

- Every spawned `hg-native.exe` child process is assigned to an anonymous Windows **Job Object** configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
- `ProcessJob` wraps the Win32 `HANDLE` and closes it automatically in `Drop`.
- If `HG-Launcher-Rust.exe` crashes or is terminated forcibly by Task Manager, the Windows kernel closes the Job Object handle and automatically terminates the supervised `hg-native.exe` process tree, preventing orphaned native runtimes.
- Unrelated processes (including Minecraft Java instances) are **never** assigned to this Job Object.

## 2. `ActiveNativeSession` Lifecycle

- Normal stop: sends authenticated `STOP` + `SHUTDOWN`, waits up to `2s` for clean exit, marks `stopped_cleanly = true`.
- Abrupt drop: synchronous, non-blocking `Drop` calls `child.try_wait()` and terminates (`kill()` + `try_wait()`) only if `stopped_cleanly` is `false`. No async work runs in `Drop`.
- Duplicate launch guard: `NativeRuntimeAdapter::launch()` checks `existing.child.try_wait()` before spawning a new instance.

## 3. `RuntimeManager` Lock Discipline (`crates/hg-runtime-manager/src/lib.rs`)

- Switched `entries` to `std::sync::RwLock` used exclusively for short synchronous in-memory metadata snapshots.
- Clones `Arc<dyn GameRuntime>` / `EntryMeta` and releases the lock **before** every `.await` (`detect`, `launch`, `shutdown`, `health`, `status`, `drain_logs`).
- Eliminates lock-held-across-await stalls and deadlock risk during hung IPC calls.

## 4. Structured Chunk-Store Probe Errors (`runtimes/hg-native-bin/src/main.rs`)

- Removed silent `let _ = store.write(...)` and `let _ = store.sync()` discards.
- Probe read/write/sync errors during `INITIALIZE` return `STORE_PROBE_FAILED` and populate `last_store_error`, flipping `healthy` to `false` in `GET_STATUS`/`HEARTBEAT`.
- Sync errors during `STOP`, `SHUTDOWN`, and final teardown are logged and recorded explicitly.
