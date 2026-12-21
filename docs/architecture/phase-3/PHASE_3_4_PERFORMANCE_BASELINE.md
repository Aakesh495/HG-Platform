# HG Platform — Phase 3.4 Windows Hardware Performance Baseline

> **Environment:** Real release measurements captured on actual Windows host hardware.  
> **CPU:** AMD Ryzen 7 5825U with Radeon Graphics (8 cores / 16 logical processors, 2000 MHz base)  
> **Memory:** 16 GB (`16,088,388 KB` visible)  
> **OS:** Microsoft Windows 11 Home Single Language (`10.0.26300`, Build `26300`)  
> **Toolchain:** `rustc 1.100.1` (`stable-x86_64-pc-windows-gnu`), `--release` profile (`opt-level = 3`, `lto = "thin"`, `codegen-units = 1`)  
> **Command:** `cargo run -p hg-core --release --example perf_baseline`  
> **Base Commit:** `2e62532dda5862035a47b7ec8978936bfcb99d2a`

---

## 1. Measured Release Baselines (`hg-core`)

| Benchmark | Samples (`n`) | min | p50 (median) | p95 | p99 | max |
|---|---:|---:|---:|---:|---:|---:|
| `engine_init_start_shutdown` (2w, 2 subs) | 50 | 525,700 ns | 635,100 ns | 804,100 ns | 846,600 ns | 1,204,100 ns |
| `fixed_timestep_clock::step` (per call) | 200 | 55 ns | 59 ns | 61 ns | 105 ns | 182 ns |
| `engine::step_frame` (2 subs, per frame) | 500 | 1,310 ns | 1,575 ns | 3,125 ns | 6,230 ns | 15,100 ns |
| `engine::diagnostics_snapshot` | 200 | 410,700 ns | 664,000 ns | 1,104,400 ns | 1,252,900 ns | 1,442,900 ns |
| `event_bus` pub+drain (1 sub, per event) | 500 | 191 ns | 193 ns | 335 ns | 801 ns | 1,617 ns |
| `event_bus` pub+drain (4 subs, per event) | 500 | 275 ns | 280 ns | 439 ns | 900 ns | 1,295 ns |
| `event_bus` pub+drain (16 subs, per event) | 500 | 617 ns | 623 ns | 1,034 ns | 1,387 ns | 2,089 ns |
| `worker_pool` roundtrip (2w, submit+wait) | 1,000 | 2,000 ns | 14,300 ns | 47,800 ns | 73,600 ns | 113,000 ns |
| `resource_store` reg+get+rem (with budget) | 500 | 325 ns | 335 ns | 530 ns | 545 ns | 4,195 ns |
| `memory_budget` reserve+drop (1t, per op) | 500 | 152 ns | 158 ns | 226 ns | 236 ns | 548 ns |

### Multi-Threaded Contention Measurement
- **`memory_budget` contention (8 threads × 5,000 ops = 40,000 ops):** `50.70 ms` total (`788,880 ops/s`)

---

## 2. Key Engineering Findings (Evidence-Based)

1. **Hot-loop overhead is tiny:** `FixedTimestepClock::step` takes `59 ns` p50; `Engine::step_frame` with 2 managed subsystems, per-subsystem timing, and slow-span scratch collection takes `1.58 µs` p50 (`<0.01%` of a 16.67 ms 60 Hz frame budget).
2. **`diagnostics_snapshot()` is intentionally cold-path:** At ~11,000 accumulated timing samples, `diagnostics_snapshot()` takes `664 µs` p50 because `hg_performance::TimingRecorder::snapshot()` clones and sorts the sample vector on demand. Calling it on user-triggered IPC `GetStatus` queries (Phase 3.3) has zero impact on frame timing; avoid polling it every frame.
3. **Sublinear event fan-out cost:** `EventBus` scales smoothly from `193 ns` (1 subscriber) to `623 ns` (16 subscribers) per event.
4. **Measurement uncertainty:** Single-session laptop measurements without locked CPU frequency or disabled OS background tasks; treat p95/p99/max tails as indicative rather than hard real-time bounds.
5. **Not benchmarked in this harness:** Live `hg-native.exe` Named Pipe RTT, `hg-chunk-store` NVMe fsync throughput, and `hg-simd` AVX2 vs scalar microbenchmarks remain separate targeted measurements for future Phase 4 tuning.
