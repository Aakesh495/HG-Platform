# Determinism and Release Benchmarks

## Determinism Guarantees

- Simulation time uses an explicit monotonic `simulation_tick: u64` and fixed `fixed_dt_secs: f64`,
  independent of wall-clock presentation time.
- System execution order is resolved deterministically via Kahn topological sort with
  `(priority, Reverse(id))` tie-breaking.
- Rule validation, interactions, cooldowns, and inventory transactions contain zero wall-clock
  dependence.
- Bitwise cross-platform IEEE-754 determinism is **not** claimed. Wall-clock timings reported in
  diagnostics are best-effort OS measurements.

## Release Benchmark Results

- **Command:** `cargo run -p hg-gameplay-engine --example gameplay_bench --release`
- **Target environment:** Windows 11 (`x86_64-pc-windows-gnu`), AMD Ryzen 7 5825U, 16 GB RAM
- **Methodology:** 1 warmup iteration + 5 measured runs; median, min, and max reported.

| Workload | Median | Min | Max |
| --- | ---: | ---: | ---: |
| Tick across 16 gameplay systems (500x) | `1.069 ms` | `1.048 ms` | `1.120 ms` |
| Rule validation + update (5,000x) | `0.442 ms` | `0.432 ms` | `0.452 ms` |
| Interaction validation + dispatch (5,000x) | `0.128 ms` | `0.081 ms` | `0.147 ms` |
| Atomic inventory transfer ping-pong (1,000x) | `0.726 ms` | `0.718 ms` | `0.751 ms` |
| Save payload JSON serialization (500x) | `0.605 ms` | `0.408 ms` | `0.636 ms` |

Synthetic fixtures measure orchestration, validation, transaction, and serialization overhead;
real games with large worlds, physics scenes, and scripts incur proportionally higher costs.
