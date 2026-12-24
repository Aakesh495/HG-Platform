//! Combined Phase 14 end-to-end soak and performance benchmark running all real HG engines
//! inside `HostOrchestrator` (`World → Physics → Entity → Gameplay → Scripting → Mods → Graphics → Save/Load`).
//!
//! Run with:
//! `cargo run -p hg-native-bin --example phase14_soak_bench --release`

#[allow(dead_code)]
#[path = "../src/host.rs"]
mod host;

use std::time::Instant;

use hg_gameplay_engine::PlayerId;
use host::HostOrchestrator;

fn percentile_us(sorted: &[u64], pct: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = (((sorted.len() - 1) as f64) * pct).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn main() {
    println!("HG Platform Phase 14 Combined Workload Benchmark & Soak Test");
    let tmp = tempfile::tempdir().expect("temp dir");

    // 1. Repeated startup / scene init / tick / shutdown reliability soak (25 cycles).
    let mut init_us = Vec::with_capacity(25);
    let mut shut_us = Vec::with_capacity(25);
    for cycle in 0..25u64 {
        let t0 = Instant::now();
        let mut orch =
            HostOrchestrator::new(Some(tmp.path().join(format!("cycle_{cycle}")))).expect("new");
        orch.initialize_scene("vertical_slice").expect("init");
        orch.start().expect("start");
        init_us.push(t0.elapsed().as_micros() as u64);

        let _ = orch.step_simulation(2).expect("step");

        let t1 = Instant::now();
        orch.shutdown();
        shut_us.push(t1.elapsed().as_micros() as u64);
    }
    init_us.sort_unstable();
    shut_us.sort_unstable();
    println!(
        "Lifecycle init (25 cycles): p50={} us, p95={} us, p99={} us",
        percentile_us(&init_us, 0.50),
        percentile_us(&init_us, 0.95),
        percentile_us(&init_us, 0.99),
    );
    println!(
        "Lifecycle shutdown (25 cycles): p50={} us, p95={} us, p99={} us",
        percentile_us(&shut_us, 0.50),
        percentile_us(&shut_us, 0.95),
        percentile_us(&shut_us, 0.99),
    );

    // 2. Active vertical-slice combined workload (600 ticks + inputs + interact + save/load).
    let mut orch = HostOrchestrator::new(Some(tmp.path().join("soak"))).expect("new soak");
    orch.initialize_scene("vertical_slice").expect("init soak");
    orch.start().expect("start soak");

    let mut step_us = Vec::with_capacity(600);
    for (seq, i) in (1u64..).zip(0..600u64) {
        let move_x = if i % 40 < 20 { 500 } else { -500 };
        let jump = i % 90 == 0;
        let cmd = HostOrchestrator::command_from_milli(1, seq, move_x, 0, jump, false, 0, 0);
        orch.submit_player_input(&cmd).expect("input");
        let t0 = Instant::now();
        let _ = orch.step_simulation(1).expect("step");
        step_us.push(t0.elapsed().as_micros() as u64);
        if i == 10 {
            let _ = orch.trigger_interact(PlayerId(1)).expect("interact");
        }
    }
    step_us.sort_unstable();
    println!(
        "Combined tick+render (600 ticks): p50={} us, p95={} us, p99={} us, max={} us",
        percentile_us(&step_us, 0.50),
        percentile_us(&step_us, 0.95),
        percentile_us(&step_us, 0.99),
        step_us.last().copied().unwrap_or(0),
    );

    // 3. Save / load round-trip latency (50 iterations).
    let mut save_us = Vec::with_capacity(50);
    let mut load_us = Vec::with_capacity(50);
    for _ in 0..50 {
        let t0 = Instant::now();
        orch.save_session("soak_slot").expect("save");
        save_us.push(t0.elapsed().as_micros() as u64);

        let t1 = Instant::now();
        let recovered = orch.load_session("soak_slot").expect("load");
        assert!(!recovered);
        load_us.push(t1.elapsed().as_micros() as u64);
    }
    save_us.sort_unstable();
    load_us.sort_unstable();
    println!(
        "Save atomic (50x): p50={} us, p95={} us, p99={} us",
        percentile_us(&save_us, 0.50),
        percentile_us(&save_us, 0.95),
        percentile_us(&save_us, 0.99),
    );
    println!(
        "Load verified (50x): p50={} us, p95={} us, p99={} us",
        percentile_us(&load_us, 0.50),
        percentile_us(&load_us, 0.95),
        percentile_us(&load_us, 0.99),
    );

    let snap = orch.snapshot();
    println!(
        "Final snapshot: tick={}, beacon_activated={}, reward_items={}, entities={}, bodies={}, frames={}",
        snap.simulation_tick,
        snap.beacon_activated,
        snap.reward_item_count,
        snap.entity_count,
        snap.body_count,
        snap.frames_submitted
    );
    orch.shutdown();
}
