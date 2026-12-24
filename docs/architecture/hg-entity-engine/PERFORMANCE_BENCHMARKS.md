# Performance Benchmarks

Reproducible harness: [`engines/hg-entity/examples/entity_bench.rs`](../../../engines/hg-entity/examples/entity_bench.rs)

## Command

```powershell
$env:CC_x86_64_pc_windows_gnu = "D:\Aakesh\Tools\w64devkit\bin\gcc.exe"
$env:AR_x86_64_pc_windows_gnu = "D:\Aakesh\Tools\w64devkit\bin\ar.exe"
cargo run -p hg-entity --release --example entity_bench
```

## Test Host Configuration

- **CPU:** AMD Ryzen 7 5825U with Radeon Graphics (8 cores / 16 logical processors)
- **Memory:** 15.34 GiB usable RAM (16 GB class DDR4)
- **OS:** Windows 11
- **Toolchain:** `rustc 1.100.1 (20ddd0171 2026-11-25)` / `cargo 1.100.1 (3acc79c0c 2026-11-05)` (`x86_64-pc-windows-gnu`)
- **Profile:** `--release` (optimized), `#![forbid(unsafe_code)]`

## Measured Output (N = 50,000 entities)

Raw output captured directly from `target\release\examples\entity_bench.exe`:

```text
=== HG Entity Engine Benchmark (N=50000, release) ===
spawn 50000:                  0.819 ms
insert 2.1*N components:    3.662 ms
random lookup 50000:          0.954 ms
query_one (50000):          0.041 ms
query_two (50000):          0.105 ms
query_excl (45000):         0.156 ms
system 10 ticks (mut 2):    1.256 ms (0.126 ms/tick)
destroy 25000:                 0.700 ms
reuse 25000:                   0.165 ms
estimated_storage_bytes:    5111808 bytes (4.88 MiB)
checksum (anti-DCE):        4874952500.0
```

## Derived Per-Operation Cost

| Workload | Total Time | Ops | Approx. Cost/Op |
|---|---|---|---|
| Spawn entities | 0.819 ms | 50,000 | ~16.4 ns / entity |
| Insert components (`Transform`, `Velocity`, 10% `Frozen`) | 3.662 ms | 105,000 | ~34.9 ns / insert |
| Handle lookup (`with_component`) | 0.954 ms | 50,000 | ~19.1 ns / lookup |
| Single-component query (`for_each_one`) | 0.041 ms | 50,000 | ~0.82 ns / entity |
| Two-component query (`for_each_two`) | 0.105 ms | 50,000 | ~2.10 ns / entity |
| Exclusion query (`for_each_two_without`) | 0.156 ms | 45,000 matched / 50,000 scanned | ~3.12 ns / scanned |
| System tick (`for_each_two_mut` x 10 ticks) | 1.256 ms | 10 ticks | 0.126 ms / tick (~0.75% of 16.67 ms 60 FPS frame) |
| Destroy half | 0.700 ms | 25,000 | ~28.0 ns / entity |
| Reuse half (FIFO free list) | 0.165 ms | 25,000 | ~6.6 ns / entity |

## Memory Footprint

- `estimated_storage_bytes`: **5,111,808 bytes (4.88 MiB)** for 50,000 entities with `EntityTransform` (24 B), `EntityVelocity` (24 B), and 10% `Frozen` marker (~102 bytes/entity including allocator slot table and sparse/dense index vectors).

## Methodology Notes & Limitations

- Single-run wall-clock measurements using `std::time::Instant` without statistical multi-iteration harness (`criterion` was not added to avoid introducing new dependencies).
- The label `random lookup 50000` in the benchmark stdout actually iterates `ids` in spawn order (sequential handle lookup), so cache hit rate is higher than uniformly shuffled random access.
- `estimated_storage_bytes` reports logical vector capacities (`capacity() * size_of::<T>()`), not OS RSS or allocator metadata overhead.
- Numbers will vary with CPU boost clocks, power mode, and background OS activity.
