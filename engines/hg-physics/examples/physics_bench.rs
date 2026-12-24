//! Multi-iteration reproducible benchmark harness for HG Physics Engine.
//!
//! Run with: `cargo run -p hg-physics --release --example physics_bench`

use std::time::Instant;

use hg_physics::{
    ColliderDescriptor, PhysicsConfig, PhysicsMaterial, PhysicsTransform, PhysicsWorld, Quat,
    QueryFilter, Ray, RigidBodyDescriptor, Shape, Vec3,
};

fn stats_ms(samples: &mut [f64]) -> (f64, f64, f64) {
    samples.sort_by(|a, b| a.total_cmp(b));
    let min = samples[0];
    let median = samples[samples.len() / 2];
    let max = samples[samples.len() - 1];
    (min, median, max)
}

fn run_once() -> (f64, f64, f64, f64, f64, f64, f64, usize, usize, u64) {
    const N: usize = 1_000;
    const STEPS: usize = 60;
    let mut world = PhysicsWorld::with_config(
        hg_physics::PhysicsWorldId::from_raw(1),
        PhysicsConfig::default(),
    )
    .unwrap();
    world.initialize().unwrap();
    world.start().unwrap();

    let ground = world
        .add_body(RigidBodyDescriptor::static_at(Vec3::ZERO))
        .unwrap();
    world
        .add_collider(ColliderDescriptor::new(
            ground,
            Shape::Plane {
                normal: Vec3::Y,
                offset: 0.0,
            },
        ))
        .unwrap();

    let t0 = Instant::now();
    let mut bodies = Vec::with_capacity(N);
    for i in 0..N {
        let x = ((i % 20) as f64) * 1.15 - 11.0;
        let z = (((i / 20) % 20) as f64) * 1.15 - 11.0;
        let y = 1.0 + ((i / 400) as f64) * 1.2;
        let b = world
            .add_body(RigidBodyDescriptor::dynamic_at(Vec3::new(x, y, z), 1.0))
            .unwrap();
        world
            .add_collider(
                ColliderDescriptor::new(b, Shape::Sphere { radius: 0.45 })
                    .with_material(PhysicsMaterial::new(0.2, 0.5).unwrap()),
            )
            .unwrap();
        bodies.push(b);
    }
    let spawn_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let mut total_bp_us = 0u64;
    let mut total_np_us = 0u64;
    let t1 = Instant::now();
    for _ in 0..STEPS {
        world.step_fixed(1.0 / 60.0);
        let s = world.diagnostics_snapshot();
        total_bp_us += s.last_broadphase_us;
        total_np_us += s.last_narrowphase_us;
    }
    let sim_per_step_ms = (t1.elapsed().as_secs_f64() * 1000.0) / STEPS as f64;
    let snap = world.diagnostics_snapshot();

    let t2 = Instant::now();
    for i in 0..500 {
        let x = ((i % 25) as f64) * 0.9 - 11.0;
        let z = ((i / 25) as f64) * 1.0 - 10.0;
        let ray = Ray::new(Vec3::new(x, 20.0, z), Vec3::new(0.0, -1.0, 0.0)).unwrap();
        let _ = world.raycast(ray, 50.0, QueryFilter::default()).unwrap();
    }
    let ray_ms = t2.elapsed().as_secs_f64() * 1000.0;

    let t3 = Instant::now();
    for i in 0..200 {
        let x = ((i % 20) as f64) * 1.1 - 10.0;
        let _ = world
            .overlap_shape(
                Shape::Sphere { radius: 1.5 },
                PhysicsTransform::new(Vec3::new(x, 1.0, 0.0), Quat::IDENTITY),
                QueryFilter::default(),
            )
            .unwrap();
    }
    let overlap_ms = t3.elapsed().as_secs_f64() * 1000.0;

    let t4 = Instant::now();
    for &b in &bodies[..N / 2] {
        let _ = world.remove_body(b).unwrap();
    }
    let remove_ms = t4.elapsed().as_secs_f64() * 1000.0;

    (
        spawn_ms,
        sim_per_step_ms,
        total_bp_us as f64 / STEPS as f64,
        total_np_us as f64 / STEPS as f64,
        ray_ms,
        overlap_ms,
        remove_ms,
        snap.active_body_count,
        snap.sleeping_body_count,
        snap.estimated_memory_bytes,
    )
}

fn main() {
    let _ = run_once(); // warmup
    const RUNS: usize = 5;
    let mut spawn = Vec::with_capacity(RUNS);
    let mut step = Vec::with_capacity(RUNS);
    let mut bp = Vec::with_capacity(RUNS);
    let mut np = Vec::with_capacity(RUNS);
    let mut ray = Vec::with_capacity(RUNS);
    let mut overlap = Vec::with_capacity(RUNS);
    let mut remove = Vec::with_capacity(RUNS);
    let mut last_active = 0;
    let mut last_sleep = 0;
    let mut last_mem = 0;

    for _ in 0..RUNS {
        let (sp, st, b, n, r, o, rm, act, slp, mem) = run_once();
        spawn.push(sp);
        step.push(st);
        bp.push(b);
        np.push(n);
        ray.push(r);
        overlap.push(o);
        remove.push(rm);
        last_active = act;
        last_sleep = slp;
        last_mem = mem;
    }

    let (sp_lo, sp_med, sp_hi) = stats_ms(&mut spawn);
    let (st_lo, st_med, st_hi) = stats_ms(&mut step);
    let (_, bp_med, _) = stats_ms(&mut bp);
    let (_, np_med, _) = stats_ms(&mut np);
    let (r_lo, r_med, r_hi) = stats_ms(&mut ray);
    let (o_lo, o_med, o_hi) = stats_ms(&mut overlap);
    let (rm_lo, rm_med, rm_hi) = stats_ms(&mut remove);

    println!("=== HG Physics Engine Benchmark (N=1000 spheres + plane, {RUNS} runs + 1 warmup, release) ===");
    println!("spawn 1000:          min {sp_lo:.3} / med {sp_med:.3} / max {sp_hi:.3} ms");
    println!("step (60 avg):       min {st_lo:.3} / med {st_med:.3} / max {st_hi:.3} ms/step");
    println!("  median bp / np:    {bp_med:.1} us / {np_med:.1} us");
    println!("  active / sleep:    {last_active} / {last_sleep}");
    println!("raycast 500 (BVH):   min {r_lo:.3} / med {r_med:.3} / max {r_hi:.3} ms");
    println!("overlap 200 (BVH):   min {o_lo:.3} / med {o_med:.3} / max {o_hi:.3} ms");
    println!("remove 500:          min {rm_lo:.3} / med {rm_med:.3} / max {rm_hi:.3} ms");
    println!(
        "estimated_memory:    {last_mem} bytes ({:.2} KiB)",
        last_mem as f64 / 1024.0
    );
}
