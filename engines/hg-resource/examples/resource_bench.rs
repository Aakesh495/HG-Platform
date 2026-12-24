//! Multi-iteration reproducible benchmark harness for HG Resource Engine.
//!
//! Run with: `cargo run -p hg-resource --release --example resource_bench`

use std::fs;
use std::sync::Arc;
use std::time::Instant;

use hg_resource::{BinaryImporter, ConfinedAssetRoot, ResourceKind, ResourceRegistry};

fn stats(samples: &mut [f64]) -> (f64, f64, f64) {
    samples.sort_by(|a, b| a.total_cmp(b));
    (
        samples[0],
        samples[samples.len() / 2],
        samples[samples.len() - 1],
    )
}

fn run_once(run_idx: usize) -> (f64, f64, f64, f64, f64, f64, u64) {
    let dir = std::env::temp_dir().join(format!("hg-res-bench-{}-{run_idx}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    const N: usize = 200;
    let payload = vec![0x5Au8; 4096];
    for i in 0..N {
        fs::write(dir.join(format!("asset_{i}.bin")), &payload).unwrap();
    }

    let root = ConfinedAssetRoot::new(&dir, 1024 * 1024).unwrap();
    // Budget holds 150 of 200 assets -> exercises real LRU eviction under pressure!
    let mut reg = ResourceRegistry::new(Some(root), 150 * 4096).unwrap();
    reg.register_importer(Arc::new(BinaryImporter::new(ResourceKind::Binary)));

    let mut ids = Vec::with_capacity(N);
    for i in 0..N {
        ids.push(
            reg.register_asset(&format!("asset_{i}.bin"), ResourceKind::Binary)
                .unwrap(),
        );
    }

    let t_load = Instant::now();
    let mut handles = Vec::with_capacity(N);
    for &id in &ids {
        handles.push(reg.load::<Vec<u8>>(id).unwrap());
    }
    let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;

    // Cache lookup (hits for tail 150, misses for evicted head 50).
    let t_lookup = Instant::now();
    let mut hits = 0usize;
    for &h in &handles {
        if reg.get(h).is_ok() {
            hits += 1;
        }
    }
    let lookup_ms = t_lookup.elapsed().as_secs_f64() * 1000.0;
    let _ = hits;

    // Build dependency chain of depth 25 & traverse reload propagation.
    for i in 1..25 {
        reg.graph_mut()
            .set_dependencies(ids[i], &[ids[i - 1]])
            .unwrap();
    }
    let t_dep = Instant::now();
    for _ in 0..100 {
        let _ = reg.graph_mut().reload_propagation_order(ids[0]).unwrap();
    }
    let dep_ms = t_dep.elapsed().as_secs_f64() * 1000.0;

    // Reload last asset.
    let t_reload = Instant::now();
    let _ = reg.reload::<Vec<u8>>(ids[N - 1]).unwrap();
    let reload_ms = t_reload.elapsed().as_secs_f64() * 1000.0;

    // Unload all loaded entries.
    let t_unload = Instant::now();
    for &id in &ids {
        let _ = reg.unload(id);
    }
    let unload_ms = t_unload.elapsed().as_secs_f64() * 1000.0;

    let snap = reg.diagnostics_snapshot(0);
    let _ = fs::remove_dir_all(&dir);
    (
        load_ms,
        lookup_ms,
        dep_ms,
        reload_ms,
        unload_ms,
        snap.cache_hit_ratio,
        snap.eviction_count,
    )
}

fn main() {
    let _ = run_once(0); // warmup
    const RUNS: usize = 5;
    let mut load = Vec::with_capacity(RUNS);
    let mut lookup = Vec::with_capacity(RUNS);
    let mut dep = Vec::with_capacity(RUNS);
    let mut reload = Vec::with_capacity(RUNS);
    let mut unload = Vec::with_capacity(RUNS);
    let mut last_hit = 0.0;
    let mut last_evict = 0;

    for i in 1..=RUNS {
        let r = run_once(i);
        load.push(r.0);
        lookup.push(r.1);
        dep.push(r.2);
        reload.push(r.3);
        unload.push(r.4);
        last_hit = r.5;
        last_evict = r.6;
    }

    let (l0, l1, l2) = stats(&mut load);
    let (k0, k1, k2) = stats(&mut lookup);
    let (d0, d1, d2) = stats(&mut dep);
    let (r0, r1, r2) = stats(&mut reload);
    let (u0, u1, u2) = stats(&mut unload);

    println!("=== HG Resource Engine Benchmark (N=200 x 4KiB, budget=150, {RUNS} runs + 1 warmup, release) ===");
    println!("load+decode+evict 200:  min {l0:.3} / med {l1:.3} / max {l2:.3} ms");
    println!("lookup 200 (hit/miss):  min {k0:.3} / med {k1:.3} / max {k2:.3} ms");
    println!("dep traverse 100x25:    min {d0:.3} / med {d1:.3} / max {d2:.3} ms");
    println!("reload 1 asset:         min {r0:.3} / med {r1:.3} / max {r2:.3} ms");
    println!("unload 200:             min {u0:.3} / med {u1:.3} / max {u2:.3} ms");
    println!(
        "cache_hit_ratio:        {:.3}  (evictions: {last_evict})",
        last_hit
    );
}
