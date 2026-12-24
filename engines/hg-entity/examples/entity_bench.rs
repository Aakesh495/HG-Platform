//! Multi-iteration reproducible benchmark harness for HG Entity Engine (sparse-set storage).
//!
//! Run with: `cargo run -p hg-entity --release --example entity_bench`

use std::time::Instant;

use hg_entity::{
    EntityScheduler, EntitySystem, EntitySystemId, EntityTransform, EntityVelocity, EntityWorld,
};

#[derive(Clone, Copy)]
struct Frozen;

struct MotionSys;
impl EntitySystem for MotionSys {
    fn id(&self) -> EntitySystemId {
        EntitySystemId::new("bench_motion")
    }
    fn run(&mut self, world: &mut EntityWorld, dt: f32) -> hg_entity::EntityResult<()> {
        world.for_each_two_mut::<EntityTransform, EntityVelocity>(|_, t, v| {
            t.x += v.vx * dt as f64;
            t.y += v.vy * dt as f64;
            t.z += v.vz * dt as f64;
        })?;
        Ok(())
    }
}

fn stats(samples: &mut [f64]) -> (f64, f64, f64) {
    samples.sort_by(|a, b| a.total_cmp(b));
    (
        samples[0],
        samples[samples.len() / 2],
        samples[samples.len() - 1],
    )
}

fn run_once() -> (f64, f64, f64, f64, f64, f64, f64, f64, f64, f64, u64, f64) {
    const N: usize = 50_000;
    let mut world = EntityWorld::new();
    world.register_component::<EntityTransform>().unwrap();
    world.register_component::<EntityVelocity>().unwrap();
    world.register_component::<Frozen>().unwrap();

    let t0 = Instant::now();
    let mut ids = Vec::with_capacity(N);
    for _ in 0..N {
        ids.push(world.spawn().unwrap());
    }
    let create_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let t1 = Instant::now();
    for (i, &id) in ids.iter().enumerate() {
        world
            .insert(
                id,
                EntityTransform {
                    x: i as f64,
                    y: 0.0,
                    z: 0.0,
                },
            )
            .unwrap();
        world
            .insert(
                id,
                EntityVelocity {
                    vx: 1.0,
                    vy: 0.0,
                    vz: -0.5,
                },
            )
            .unwrap();
        if i % 10 == 0 {
            world.insert(id, Frozen).unwrap();
        }
    }
    let insert_ms = t1.elapsed().as_secs_f64() * 1000.0;

    let mut sum = 0.0;
    let t2 = Instant::now();
    for &id in &ids {
        world
            .with_component::<EntityTransform, _>(id, |t| {
                if let Some(tf) = t {
                    sum += tf.x;
                }
            })
            .unwrap();
    }
    let seq_lookup_ms = t2.elapsed().as_secs_f64() * 1000.0;

    // Deterministic xorshift64 pseudo-random lookup permutation.
    let mut perm = ids.clone();
    let mut rng = 0x9E37_79B9_7F4A_7C15_u64;
    for i in (1..perm.len()).rev() {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let j = (rng as usize) % (i + 1);
        perm.swap(i, j);
    }
    let t2b = Instant::now();
    for &id in &perm {
        world
            .with_component::<EntityTransform, _>(id, |t| {
                if let Some(tf) = t {
                    sum += tf.x;
                }
            })
            .unwrap();
    }
    let rand_lookup_ms = t2b.elapsed().as_secs_f64() * 1000.0;

    let t3 = Instant::now();
    world
        .for_each_one::<EntityTransform>(|_, t| {
            sum += t.x;
        })
        .unwrap();
    let q1_ms = t3.elapsed().as_secs_f64() * 1000.0;

    let t4 = Instant::now();
    world
        .for_each_two::<EntityTransform, EntityVelocity>(|_, t, v| {
            sum += t.x + v.vx;
        })
        .unwrap();
    let q2_ms = t4.elapsed().as_secs_f64() * 1000.0;

    let t5 = Instant::now();
    world
        .for_each_two_without::<EntityTransform, EntityVelocity, Frozen>(|_, t, v| {
            sum += t.x + v.vz;
        })
        .unwrap();
    let qex_ms = t5.elapsed().as_secs_f64() * 1000.0;

    let mut sched = EntityScheduler::new();
    sched.register(MotionSys).unwrap();
    sched.init_all(&mut world).unwrap();
    let t6 = Instant::now();
    for _ in 0..10 {
        sched.run_tick(&mut world, 1.0 / 60.0).unwrap();
    }
    let sys_tick_ms = (t6.elapsed().as_secs_f64() * 1000.0) / 10.0;

    let est_bytes = world.estimated_bytes();

    let t7 = Instant::now();
    for &id in &ids[..N / 2] {
        world.destroy_entity(id).unwrap();
    }
    let destroy_half_ms = t7.elapsed().as_secs_f64() * 1000.0;

    let t8 = Instant::now();
    for _ in 0..(N / 2) {
        let _ = world.spawn().unwrap();
    }
    let reuse_half_ms = t8.elapsed().as_secs_f64() * 1000.0;

    (
        create_ms,
        insert_ms,
        seq_lookup_ms,
        rand_lookup_ms,
        q1_ms,
        q2_ms,
        qex_ms,
        sys_tick_ms,
        destroy_half_ms,
        reuse_half_ms,
        est_bytes,
        sum,
    )
}

fn main() {
    let _ = run_once(); // warmup
    const RUNS: usize = 5;
    let mut create = Vec::with_capacity(RUNS);
    let mut insert = Vec::with_capacity(RUNS);
    let mut seq = Vec::with_capacity(RUNS);
    let mut rnd = Vec::with_capacity(RUNS);
    let mut q1 = Vec::with_capacity(RUNS);
    let mut q2 = Vec::with_capacity(RUNS);
    let mut qex = Vec::with_capacity(RUNS);
    let mut sys = Vec::with_capacity(RUNS);
    let mut dst = Vec::with_capacity(RUNS);
    let mut rse = Vec::with_capacity(RUNS);
    let mut bytes = 0u64;
    let mut sum = 0.0f64;

    for _ in 0..RUNS {
        let r = run_once();
        create.push(r.0);
        insert.push(r.1);
        seq.push(r.2);
        rnd.push(r.3);
        q1.push(r.4);
        q2.push(r.5);
        qex.push(r.6);
        sys.push(r.7);
        dst.push(r.8);
        rse.push(r.9);
        bytes = r.10;
        sum = r.11;
    }

    let (c0, c1, c2) = stats(&mut create);
    let (i0, i1, i2) = stats(&mut insert);
    let (s0, s1, s2) = stats(&mut seq);
    let (r0, r1, r2) = stats(&mut rnd);
    let (q10, q11, q12) = stats(&mut q1);
    let (q20, q21, q22) = stats(&mut q2);
    let (qx0, qx1, qx2) = stats(&mut qex);
    let (sy0, sy1, sy2) = stats(&mut sys);
    let (d0, d1, d2) = stats(&mut dst);
    let (re0, re1, re2) = stats(&mut rse);

    println!("=== HG Entity Engine Benchmark (N=50000, {RUNS} runs + 1 warmup, release) ===");
    println!("spawn 50000:            min {c0:.3} / med {c1:.3} / max {c2:.3} ms");
    println!("insert 2.1*N:           min {i0:.3} / med {i1:.3} / max {i2:.3} ms");
    println!("seq lookup 50000:       min {s0:.3} / med {s1:.3} / max {s2:.3} ms");
    println!("rand lookup 50000:      min {r0:.3} / med {r1:.3} / max {r2:.3} ms");
    println!("query_one (50000):      min {q10:.3} / med {q11:.3} / max {q12:.3} ms");
    println!("query_two (50000):      min {q20:.3} / med {q21:.3} / max {q22:.3} ms");
    println!("query_excl (45000):     min {qx0:.3} / med {qx1:.3} / max {qx2:.3} ms");
    println!("system tick (mut 2):    min {sy0:.3} / med {sy1:.3} / max {sy2:.3} ms/tick");
    println!("destroy 25000:          min {d0:.3} / med {d1:.3} / max {d2:.3} ms");
    println!("reuse 25000:            min {re0:.3} / med {re1:.3} / max {re2:.3} ms");
    println!(
        "estimated_storage:      {bytes} bytes ({:.2} MiB)",
        bytes as f64 / (1024.0 * 1024.0)
    );
    println!("checksum (anti-DCE):    {sum:.1}");
}
