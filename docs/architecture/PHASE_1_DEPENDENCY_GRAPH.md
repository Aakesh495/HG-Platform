# HG Platform — Phase 1 Dependency Graph

```text
apps/hg-launcher
 ├── hg-platform-core
 ├── hg-security
 ├── hg-logging ──────────► hg-security
 ├── hg-network ──────────► hg-security
 ├── hg-hardware
 ├── hg-ipc
 ├── hg-runtime-api
 ├── hg-runtime-manager ──► hg-logging, hg-runtime-api
 ├── hg-runtime-java ─────► hg-logging, hg-runtime-api
 └── hg-runtime-native ───► hg-ipc, hg-logging, hg-platform-core, hg-runtime-api

Standalone binary: runtimes/hg-runtime-native (bin: hg-native)
 └── hg-ipc, hg-logging, hg-platform-core, hg-runtime-api
```

## Acyclicity & Isolation Guarantees

- **Zero circular dependencies** across all 11 workspace crates.
- **`hg-native.exe`** does **not** depend on `egui`, `eframe`, `rusqlite`, `reqwest`, or `hg-runtime-java`.
- **`hg-runtime-api`** is a pure contract crate with minimal dependencies (`async-trait`, `serde`, `serde_json`, `thiserror`).
- **`hg-security`** owns all Windows DPAPI `unsafe` blocks (`6` lines total, each documented with `// SAFETY:`).
