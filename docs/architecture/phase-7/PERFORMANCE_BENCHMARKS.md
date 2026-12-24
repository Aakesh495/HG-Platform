# Performance Benchmarks

Reproducible harness: [`engines/hg-resource/examples/resource_bench.rs`](../../../engines/hg-resource/examples/resource_bench.rs)

## Host Configuration

- **CPU:** AMD Ryzen 7 5825U with Radeon Graphics (8 cores / 16 logical processors)
- **Memory:** 15.34 GiB usable RAM (16 GB class DDR4)
- **OS:** Windows 11, NVMe SSD
- **Profile:** `--release`, `#![forbid(unsafe_code)]`, 1 warmup + 5 measured runs

## Measured Output (`N = 200 × 4 KiB`, `budget = 150` entries)

```text
=== HG Resource Engine Benchmark (N=200 x 4KiB, budget=150, 5 runs + 1 warmup, release) ===
load+decode+evict 200:  min 77.009 / med 82.523 / max 95.769 ms
lookup 200 (hit/miss):  min 0.019 / med 0.024 / max 0.045 ms
dep traverse 100x25:    min 0.283 / med 0.292 / max 0.374 ms
reload 1 asset:         min 0.322 / med 0.356 / max 0.612 ms
unload 200:             min 0.120 / med 0.123 / max 0.150 ms
cache_hit_ratio:        0.750  (evictions: 50)
```

## Notes & Limitations

- `load+decode+evict 200` includes cold OS file open + `symlink_metadata` + `canonicalize` + SHA-256 hashing + 50 real LRU evictions on Windows NTFS (~0.41 ms/file).
- `lookup 200` achieves `0.024 ms` median (~120 ns/lookup including LRU recency queue update) and exact `0.750` hit ratio (`150` cached / `50` evicted).
- `dep traverse 100x25` traverses 100 reload-propagation queries across a 25-deep linear chain in `0.292 ms` median.
- Local Windows GNU build note: compiling `tempfile` (`windows-sys 0.61`) for `--release` examples needs `dlltool.exe` on `PATH` for the `windows-sys` compile step only, then linking without `w64devkit\bin` on `PATH` so `rustc` retains `self-contained/libgcc_eh.a`. CI MSVC builds cleanly.
