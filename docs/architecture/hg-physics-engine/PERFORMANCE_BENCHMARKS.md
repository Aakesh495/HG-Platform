# Performance Benchmarks

Reproducible harness: [`engines/hg-physics/examples/physics_bench.rs`](../../../engines/hg-physics/examples/physics_bench.rs)

## Command

```powershell
$env:CC_x86_64_pc_windows_gnu = "D:\Aakesh\Tools\w64devkit\bin\gcc.exe"
$env:AR_x86_64_pc_windows_gnu = "D:\Aakesh\Tools\w64devkit\bin\ar.exe"
cargo run -p hg-physics --release --example physics_bench
```

## Test Host Configuration

- **CPU:** AMD Ryzen 7 5825U with Radeon Graphics (8 cores / 16 logical processors)
- **Memory:** 15.34 GiB usable RAM (16 GB class DDR4)
- **OS:** Windows 11
- **Toolchain:** `rustc 1.100.1` (`x86_64-pc-windows-gnu`), `--release`, `#![forbid(unsafe_code)]`

## Measured Output (`N = 1,000` dynamic spheres + static ground plane)

Raw output captured directly from `target\release\examples\physics_bench.exe`:

```text
=== HG Physics Engine Benchmark (N=1000 dynamic spheres + ground plane, release) ===
spawn 1000 bodies+colliders:   0.203 ms
simulate 60 fixed steps:       34.589 ms (0.576 ms/step)
  avg broadphase:             99.0 us/step
  avg narrowphase:            29.2 us/step
  avg solver+integrate:       427.1 us/step
  last pairs / contacts:      1600 / 800
  active / sleeping bodies:   600 / 400
raycast 500 (500 hits):       6.339 ms
overlap 200 (4250 hits):    2.589 ms
remove 500:                   0.507 ms
estimated_memory_bytes:       899152 bytes (878.08 KiB)
```

## Analysis & Limitations

- Average full physics step (`0.576 ms`) consumes ~3.5% of a `16.67 ms` 60 FPS frame budget for 1,000 colliding rigid bodies, with 400 bodies naturally entering sleep by step 60.
- `avg solver+integrate` (`427.1 us/step`) dominates step time; future optimization candidates include removing per-step `Vec` allocations for `solver_contacts` / `constraint_entries` and introducing a BVH for large static query scenes.
- Single-run wall-clock `std::time::Instant` measurements; numbers vary with CPU boost clocks and background OS activity.
- `estimated_memory_bytes` reflects logical vector capacities, not OS RSS or allocator metadata.
