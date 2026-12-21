//! Reproducible performance baseline harness for `hg-core`.
//!
//! Run in release mode for valid measurements:
//! ```powershell
//! cargo run -p hg-core --release --example perf_baseline
//! ```
//!
//! Zero extra dependencies; reports median (p50), p95, p99, min, and max timings.

use std::any::Any;
use std::collections::HashMap;
use std::hint::black_box;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use hg_core::{
    BudgetConfig, Engine, EngineConfig, EngineResult, EventBus, FixedTimestepClock, LoopConfig,
    MemoryBudgetManager, OverflowPolicy, ResourceStore, Subsystem, SubsystemBudgetLimit,
    SubsystemContext, SubsystemDescriptor, SubsystemId, TaskOutcome, WorkerPool, WorkerPoolConfig,
};
use hg_performance::Registry;

const ID_A: SubsystemId = SubsystemId::new("bench_a");
const ID_B: SubsystemId = SubsystemId::new("bench_b");
const DEPS_B: &[SubsystemId] = &[ID_A];

struct NoopSubA;
impl Subsystem for NoopSubA {
    fn descriptor(&self) -> SubsystemDescriptor {
        SubsystemDescriptor {
            id: ID_A,
            dependencies: &[],
            update_priority: 0,
        }
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn fixed_update(&mut self, _ctx: &mut SubsystemContext<'_>, _dt: Duration) -> EngineResult<()> {
        Ok(())
    }
}

struct NoopSubB;
impl Subsystem for NoopSubB {
    fn descriptor(&self) -> SubsystemDescriptor {
        SubsystemDescriptor {
            id: ID_B,
            dependencies: DEPS_B,
            update_priority: 1,
        }
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn fixed_update(&mut self, _ctx: &mut SubsystemContext<'_>, _dt: Duration) -> EngineResult<()> {
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct BenchEvent(u64);

fn summarize(label: &str, mut samples_ns: Vec<u64>) {
    samples_ns.sort_unstable();
    let n = samples_ns.len();
    let pct = |p: usize| samples_ns[((n - 1) * p) / 100];
    println!(
        "{:<42} n={:<6} min={:>8} ns  p50={:>8} ns  p95={:>8} ns  p99={:>8} ns  max={:>10} ns",
        label,
        n,
        samples_ns[0],
        pct(50),
        pct(95),
        pct(99),
        samples_ns[n - 1]
    );
}

fn bench_engine_init_shutdown() {
    // Warm-up
    for _ in 0..3 {
        let mut e = Engine::builder(EngineConfig::default())
            .unwrap()
            .with_worker_pool_config(WorkerPoolConfig {
                worker_count: Some(2),
                ..WorkerPoolConfig::default()
            })
            .register_subsystem(NoopSubA)
            .unwrap()
            .register_subsystem(NoopSubB)
            .unwrap()
            .build()
            .unwrap();
        e.initialize().unwrap();
        e.start().unwrap();
        e.shutdown().unwrap();
    }

    let mut samples = Vec::with_capacity(50);
    for _ in 0..50 {
        let t0 = Instant::now();
        let mut e = Engine::builder(EngineConfig::default())
            .unwrap()
            .with_worker_pool_config(WorkerPoolConfig {
                worker_count: Some(2),
                ..WorkerPoolConfig::default()
            })
            .register_subsystem(NoopSubA)
            .unwrap()
            .register_subsystem(NoopSubB)
            .unwrap()
            .build()
            .unwrap();
        e.initialize().unwrap();
        e.start().unwrap();
        e.shutdown().unwrap();
        samples.push(u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX));
    }
    summarize("engine_init_start_shutdown (2w,2sub)", samples);
}

fn bench_fixed_clock() {
    let mut clock = FixedTimestepClock::new(&LoopConfig::default()).unwrap();
    let dt = Duration::from_nanos(16_666_666);
    for _ in 0..10_000 {
        black_box(clock.step(dt));
    }
    let mut samples = Vec::with_capacity(200);
    for _ in 0..200 {
        let t0 = Instant::now();
        for _ in 0..500 {
            black_box(clock.step(dt));
        }
        samples.push(u64::try_from(t0.elapsed().as_nanos() / 500).unwrap_or(u64::MAX));
    }
    summarize("fixed_timestep_clock::step (per call)", samples);
}

fn bench_engine_step_frame() {
    let mut e = Engine::builder(EngineConfig::default())
        .unwrap()
        .with_loop_config(LoopConfig {
            fixed_tick_hz: 60,
            ..LoopConfig::default()
        })
        .with_worker_pool_config(WorkerPoolConfig {
            worker_count: Some(1),
            ..WorkerPoolConfig::default()
        })
        .register_subsystem(NoopSubA)
        .unwrap()
        .register_subsystem(NoopSubB)
        .unwrap()
        .build()
        .unwrap();
    e.initialize().unwrap();
    e.start().unwrap();
    let dt = e.engine_loop().fixed_dt();

    for _ in 0..1_000 {
        black_box(e.step_frame(dt).unwrap());
    }
    let mut samples = Vec::with_capacity(500);
    for _ in 0..500 {
        let t0 = Instant::now();
        for _ in 0..20 {
            black_box(e.step_frame(dt).unwrap());
        }
        samples.push(u64::try_from(t0.elapsed().as_nanos() / 20).unwrap_or(u64::MAX));
    }
    summarize("engine::step_frame (2 subs, per frame)", samples);

    let mut snap_samples = Vec::with_capacity(200);
    for _ in 0..200 {
        let t0 = Instant::now();
        let snap = e.diagnostics_snapshot();
        black_box(snap);
        snap_samples.push(u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX));
    }
    summarize("engine::diagnostics_snapshot", snap_samples);

    e.shutdown().unwrap();
}

fn bench_event_bus(subs: usize) {
    let bus = EventBus::new(1024, OverflowPolicy::DropOldest);
    let readers: Vec<_> = (0..subs).map(|_| bus.subscribe::<BenchEvent>()).collect();
    let mut buf = Vec::with_capacity(64);
    for i in 0..1_000u64 {
        bus.publish(BenchEvent(i)).unwrap();
        for r in &readers {
            r.drain_into(&mut buf);
            if let Some(ev) = buf.first() {
                black_box(ev.0);
            }
            buf.clear();
        }
    }
    let mut samples = Vec::with_capacity(500);
    for b in 0..500u64 {
        let t0 = Instant::now();
        for i in 0..100u64 {
            bus.publish(BenchEvent(b * 100 + i)).unwrap();
        }
        for r in &readers {
            r.drain_into(&mut buf);
            if let Some(ev) = buf.first() {
                black_box(ev.0);
            }
            buf.clear();
        }
        samples.push(u64::try_from(t0.elapsed().as_nanos() / 100).unwrap_or(u64::MAX));
    }
    summarize(
        &format!("event_bus pub+drain ({subs} subs, per ev)"),
        samples,
    );
}

fn bench_worker_pool() {
    let reg = Registry::new();
    let mut pool = WorkerPool::new(
        WorkerPoolConfig {
            worker_count: Some(2),
            queue_capacity: 256,
            ..WorkerPoolConfig::default()
        },
        &reg,
    )
    .unwrap();
    for i in 0..100u64 {
        assert_eq!(
            pool.try_submit(move |_| i + 1).unwrap().wait(),
            TaskOutcome::Completed(i + 1)
        );
    }
    let mut samples = Vec::with_capacity(1_000);
    for i in 0..1_000u64 {
        let t0 = Instant::now();
        let h = pool
            .try_submit(move |_| black_box(i.wrapping_mul(3)))
            .unwrap();
        black_box(h.wait());
        samples.push(u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX));
    }
    pool.shutdown();
    summarize("worker_pool roundtrip (2w, submit+wait)", samples);
}

fn bench_resources_and_memory() {
    let reg = Registry::new();
    let mut subs = HashMap::new();
    subs.insert(
        "bench_a".to_owned(),
        SubsystemBudgetLimit {
            soft_limit_bytes: 8 * 1024 * 1024,
            hard_limit_bytes: 16 * 1024 * 1024,
        },
    );
    let mem = Arc::new(
        MemoryBudgetManager::new(
            BudgetConfig {
                global_hard_limit_bytes: 32 * 1024 * 1024,
                global_soft_ratio: 0.85,
                subsystems: subs,
            },
            &reg,
        )
        .unwrap(),
    );

    let mut store = ResourceStore::<u64>::new(ID_A, 1024);
    let mut res_samples = Vec::with_capacity(500);
    for batch in 0..500u64 {
        let t0 = Instant::now();
        for i in 0..20u64 {
            let id = store
                .register(None, "blob", batch * 20 + i, 1024, batch, mem.as_ref())
                .unwrap();
            black_box(store.get(id));
            black_box(store.remove(id, mem.as_ref()).unwrap());
        }
        res_samples.push(u64::try_from(t0.elapsed().as_nanos() / 20).unwrap_or(u64::MAX));
    }
    summarize("resource_store reg+get+rem (with budget)", res_samples);

    let mut mem_samples = Vec::with_capacity(500);
    for _ in 0..500 {
        let t0 = Instant::now();
        for _ in 0..50 {
            let tok = mem.try_reserve(ID_A, 1024).unwrap();
            black_box(tok.bytes());
            drop(tok);
        }
        mem_samples.push(u64::try_from(t0.elapsed().as_nanos() / 50).unwrap_or(u64::MAX));
    }
    summarize("memory_budget reserve+drop (1t, per op)", mem_samples);

    let t0 = Instant::now();
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let m = Arc::clone(&mem);
            thread::spawn(move || {
                for _ in 0..5_000 {
                    let tok = m.try_reserve(ID_A, 256).unwrap();
                    black_box(tok.bytes());
                    drop(tok);
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let elapsed = t0.elapsed();
    println!(
        "{:<42} 8 threads x 5000 ops = 40000 ops in {:.2} ms ({:.0} ops/s)",
        "memory_budget contention (8t)",
        elapsed.as_secs_f64() * 1000.0,
        40_000.0 / elapsed.as_secs_f64()
    );
}

fn main() {
    println!("HG Core Engine — Release Performance Baseline");
    println!("-------------------------------------------------------------------------------------------");
    bench_engine_init_shutdown();
    bench_fixed_clock();
    bench_engine_step_frame();
    bench_event_bus(1);
    bench_event_bus(4);
    bench_event_bus(16);
    bench_worker_pool();
    bench_resources_and_memory();
}
