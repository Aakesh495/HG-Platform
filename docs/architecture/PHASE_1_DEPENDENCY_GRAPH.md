# HG Platform — Phase 1 Dependency Graph

```text
apps/hg-launcher (HG-Launcher-Rust.exe — MIT)
 ├── hg-platform-core (MIT)
 ├── hg-security (MIT)
 ├── hg-logging (MIT) ──────────► hg-security
 ├── hg-network (MIT) ──────────► hg-security
 ├── hg-hardware (MIT)
 ├── hg-ipc (MIT)
 ├── hg-runtime-api (MIT)
 ├── hg-runtime-manager (MIT) ──► hg-logging, hg-runtime-api
 ├── hg-runtime-java (MIT) ─────► hg-runtime-api
 └── hg-runtime-native (lib) ───► hg-ipc, hg-logging, hg-platform-core, hg-runtime-api
                                  (does NOT link engines/hg-* into hg-launcher!)

Standalone binary: runtimes/hg-runtime-native (bin: hg-native.exe — LGPL-3.0-or-later)
 ├── hg-ipc
 ├── hg-logging
 ├── hg-platform-core
 ├── hg-runtime-api
 ├── hg-simd (LGPL-3.0-or-later, 0 external deps)
 ├── hg-chunk-store (LGPL-3.0-or-later, 1 dep: xxhash-rust)
 └── hg-performance (LGPL-3.0-or-later, 1 dep: serde)
```

> **Note:** In `runtimes/hg-runtime-native/Cargo.toml`, `engines/hg-*` are used exclusively by the `hg-native.exe` runtime process. A future Cargo feature or split (`hg-native-client` vs `hg-native-bin`) can keep `apps/hg-launcher`'s dependency lock completely free of `LGPL-3.0-or-later` crates at compile time as well as link time.
