# Performance Benchmarks

Reproducible harness: [`engines/hg-audio/examples/audio_bench.rs`](../../../engines/hg-audio/examples/audio_bench.rs)

## Host Configuration

- **CPU:** AMD Ryzen 7 5825U with Radeon Graphics (8 cores / 16 logical processors)
- **Memory:** 15.34 GiB usable RAM (16 GB class DDR4)
- **OS:** Windows 11
- **Format:** `48_000 Hz` stereo, `512` frames/block (**`10.67 ms` real-time deadline**), 100 blocks/run, 1 warmup + 5 measured runs (`--release`, `#![forbid(unsafe_code)]`)

## Measured Output

```text
=== HG Audio Engine Benchmark (48kHz stereo, 512 frames = 10.67ms deadline, 5 runs + 1 warmup, release) ===
mix 8 spatial voices:      min 0.024 / med 0.025 / max 0.041 ms/block
mix 32 spatial voices:     min 0.072 / med 0.074 / max 0.080 ms/block
mix 64 spatial voices:     min 0.137 / med 0.146 / max 0.149 ms/block
mix 64 + LPF + Reverb:     min 0.150 / med 0.154 / max 0.170 ms/block
decode 1s stereo WAV:      min 0.152 / med 0.156 / max 0.180 ms
```

## Real-Time Headroom

| Workload | Median Time / Block | % of `10.67 ms` Deadline |
|---|---|---|
| 8 spatial voices | `0.025 ms` | **0.23%** |
| 32 spatial voices | `0.074 ms` | **0.69%** |
| 64 spatial voices | `0.146 ms` | **1.37%** |
| 64 spatial voices + Biquad LPF + Schroeder Reverb | `0.154 ms` | **1.44%** |
| Decode 1s stereo WAV (off audio thread) | `0.156 ms` | N/A (background) |

All workloads comfortably beat the `< 5%` single-core CPU target on the Ryzen 7 5825U.
