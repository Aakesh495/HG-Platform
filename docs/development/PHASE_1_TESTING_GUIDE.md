# HG Platform — Phase 1 Testing Guide

## Automated Test Coverage

| Crate | Test Focus |
|---|---|
| `hg-platform-core` | Atomic config save/load, validation bounds, legacy path preservation, `TtlCache` expiration |
| `hg-security` | Path traversal rejection, regex secret redaction, DPAPI/AES roundtrip |
| `hg-logging` | Bounded ring-buffer eviction, secret redaction in memory & rotated file logs |
| `hg-ipc` | Pipe name validation, version mismatch, path validation, oversized/truncated frames, timeout, Windows Named Pipe handshake/heartbeat/shutdown |
| `hg-runtime-api` | Legal and illegal `RuntimeState` state-machine transitions |
| `hg-runtime-manager` | Multi-runtime discovery, launch/stop, crash isolation between runtimes |
| `hg-runtime-java` | Portable classpath separator, empty-dir detection, runtime capability flags |
| `hg-runtime-native` | End-to-end test spawning `hg-native.exe`, executing `HELLO` → early `START` rejection → `INITIALIZE` → `GET_RUNTIME_INFO` → `START` → `HEARTBEAT` → `GET_STATUS` → `STOP` → `SHUTDOWN`, confirming clean exit & log creation |
| `hg-launcher` | Existing `migration_suite` (10 tests: DB backup/migration, DPAPI, security, UUID, JVM args, mods/safe mode, 3D skin preview, fast HW detect) |

## Running Tests

```powershell
cargo test --workspace
```

Live end-to-end Minecraft Java verification tests (`launch_benchmark`, `live_verification`) interact with `%APPDATA%\HG-Launcher` and are excluded from CI by default; run them explicitly only on a configured Windows environment with a valid instance and Java runtime.
