# Phase 14 Combined Workload Benchmark & Soak Results

- **Command:** `cargo run -p hg-native-bin --example phase14_soak_bench --release`
- **Target environment:** Windows 11 (`x86_64-pc-windows-gnu`), AMD Ryzen 7 5825U, 16 GB RAM
- **Engine graph:** `WorldEngine` + `PhysicsWorld` + `EntityWorld` + `ResourceRegistry` +
  `ModEngine` + `ScriptingEngine` (shared `wasmi::Engine`) + `GameplayEngine` +
  `HeadlessGraphicsBackend`

| Workload | Samples | P50 | P95 | P99 | Max |
| --- | ---: | ---: | ---: | ---: | ---: |
| Lifecycle init (`new + init + start`) | 25 cycles | `1,022 us` | `1,444 us` | `1,489 us` | — |
| Lifecycle shutdown | 25 cycles | `1 us` | `2 us` | `7 us` | — |
| Combined tick + physics + entity sync + gameplay + script + frame packet | 600 ticks | `3 us` | `4 us` | `5 us` | `25 us` |
| Save atomic (`.hgsave`, SHA-256) | 50x | `1,225 us` | `1,378 us` | `1,440 us` | — |
| Load verified (`.hgsave`, SHA-256) | 50x | `738 us` | `1,722 us` | `9,145 us` | — |

Final snapshot after 600 ticks: `tick=600`, `beacon_activated=true`, `reward_items=1`,
`entities=2`, `bodies=3`, `frames=600`.

Caveat: Measurements reflect the headless graphics backend with minimal vertical-slice geometry;
GPU frame presentation and physical audio output will add real hardware latency once enabled.
Peak OS RSS and CPU% profiling across long multi-hour soaks remain future work.
