# HG Mod Engine — Performance Benchmarks

## Hardware & Environment

- **CPU:** AMD Ryzen 7 5825U (8 cores / 16 threads)
- **RAM:** 16 GB DDR4 (15.34 GiB usable)
- **OS:** Windows 11 (64-bit)
- **Rust:** `rustc 1.100.1` (`stable-x86_64-pc-windows-gnu`, `rust-lld.exe` + `w64devkit`)
- **Dependencies:** `wasmi 2.0.6` (`deterministic`, no `wat`/`memory64`), `semver 1.0.28`, `zip 9.10.0`
- **Command:** `cargo run --release --locked -p hg-mod-engine --example mod_bench`
- **Protocol:** 1 warmup iteration + 5 measured runs

## Measured Results (`--release`)

| Workload | Min (ms) | Median (ms) | Max (ms) | Median per op |
|---|---:|---:|---:|---:|
| Manifest parse (`2,000` ops) | 4.036 | **4.419** | 6.687 | ~2.21 µs |
| Dependency resolve, 32-mod chain (`200x`) | 8.011 | **8.529** | 11.523 | ~42.6 µs |
| WASM init + activate (`1` mod, fresh `ModEngine`) | 0.087 | **0.103** | 0.172 | ~103 µs |
| WASM event dispatch (`5,000x`, fuel-metered) | 0.954 | **0.991** | 1.053 | ~198 ns |
| WASM hot reload (`10x`) | 0.315 | **0.354** | 0.485 | ~35.4 µs |

## Methodology & Limitations

- Synthetic minimal WASM module (`memory` + `hg_init` + `hg_on_event`). Larger production mods with heavier bytecode, many assets, or disk-backed `.hgmod` decompression will incur higher initialization and I/O costs.
- OS-level peak RSS delta was not measured in this microbenchmark; logical memory caps are enforced via `StoreLimitsBuilder` and reported through `hg.mod.total_memory_bytes`.
- Single `wasmi::Engine` is shared across mods and zero OS threads are spawned per mod.
