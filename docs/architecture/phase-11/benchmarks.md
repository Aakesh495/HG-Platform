# Phase 11 Benchmark Methodology and Results

## Environment

- **Hardware target:** AMD Ryzen 7 5825U (8C/16T), 16 GB RAM, integrated AMD Radeon graphics
- **OS:** Windows 11 (`x86_64-pc-windows-gnu`)
- **Command:** `cargo run -p hg-scripting-engine --example script_bench --release`
- **Methodology:** 1 warmup iteration followed by 5 measured runs; median, min, and max wall-clock
  timings reported in milliseconds (`std::time::Instant`). Memory reported is the logical
  linear-memory estimate (`data_size`), not OS-enforced RSS.
- **Dependencies:** `wasmi 2.0.6` (shared engine, fuel metering enabled, deterministic execution).

## Measured Results

| Workload | Median | Min | Max |
| --- | ---: | ---: | ---: |
| Init + Activate (1 script) | `0.085 ms` | `0.078 ms` | `0.104 ms` |
| Host API call `hg_script_get_tick` (2,000x) | `0.328 ms` | `0.320 ms` | `0.459 ms` |
| Event dispatch `game.tick` (2,000x) | `1.879 ms` | `1.866 ms` | `1.912 ms` |
| Controlled hot reload (10x) | `0.937 ms` | `0.924 ms` | `0.962 ms` |
| Scheduler `step_tick` across 16 active scripts (100 ticks) | `1.522 ms` | `1.494 ms` | `1.558 ms` |

**16-script snapshot:** `active = 16`, `logical_mem_est = 1,048,576 B` (1 MiB logical linear
memory across 16 × 64 KiB pages), `total_fuel = 20,128`.

## Caveats

- Minimal synthetic WASM fixtures measure runtime, ABI, scheduler, event, and reload overhead;
  real gameplay scripts with complex logic or larger linear memories will consume proportionally
  more fuel, time, and memory.
- Wall-clock timings are best-effort measurements influenced by OS scheduling and CPU frequency
  scaling.
