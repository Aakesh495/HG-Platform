//! Reproducible benchmark harness for HG Physics Engine.
//!
//! Run with: `cargo run -p hg-physics --release --example physics_bench`

use std::time::Instant;

use hg_physics::{
    ColliderDescriptor, PhysicsConfig, PhysicsMaterial, PhysicsTransform, PhysicsWorld,
    QueryFilter, Ray, RigidBodyDescriptor, Shape, Vec3,
};

fn main() {
    const N: usize = 1_000;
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
    let mut total_solve_us = 0u64;
    let t1 = Instant::now();
    const STEPS: usize = 60;
    for _ in 0..STEPS {
        world.step_fixed(1.0 / 60.0);
        let s = world.diagnostics_snapshot();
        total_bp_us += s.last_broadphase_us;
        total_np_us += s.last_narrowphase_us;
        total_solve_us += s.last_solver_us;
    }
    let sim_ms = t1.elapsed().as_secs_f64() * 1000.0;

    let snap = world.diagnostics_snapshot();

    let t2 = Instant::now();
    let mut ray_hits = 0usize;
    for i in 0..500 {
        let x = ((i % 25) as f64) * 0.9 - 11.0;
        let z = ((i / 25) as f64) * 1.0 - 10.0;
        let ray = Ray::new(Vec3::new(x, 20.0, z), Vec3::new(0.0, -1.0, 0.0)).unwrap();
        if world
            .raycast(ray, 50.0, QueryFilter::default())
            .unwrap()
            .is_some()
        {
            ray_hits += 1;
        }
    }
    let ray_ms = t2.elapsed().as_secs_f64() * 1000.0;

    let t3 = Instant::now();
    let mut overlap_total = 0usize;
    for i in 0..200 {
        let x = ((i % 20) as f64) * 1.1 - 10.0;
        let hits = world
            .overlap_shape(
                Shape::Sphere { radius: 1.5 },
                PhysicsTransform::new(Vec3::new(x, 1.0, 0.0), hg_physics::Quat::IDENTITY),
                QueryFilter::default(),
            )
            .unwrap();
        overlap_total += hits.len();
    }
    let overlap_ms = t3.elapsed().as_secs_f64() * 1000.0;

    let t4 = Instant::now();
    for &b in &bodies[..N / 2] {
        let _ = world.remove_body(b).unwrap();
    }
    let remove_ms = t4.elapsed().as_secs_f64() * 1000.0;

    println!("=== HG Physics Engine Benchmark (N={N} dynamic spheres + ground plane, release) ===");
    println!("spawn {N} bodies+colliders:   {spawn_ms:.3} ms");
    println!(
        "simulate {STEPS} fixed steps:       {sim_ms:.3} ms ({:.3} ms/step)",
        sim_ms / STEPS as f64
    );
    println!(
        "  avg broadphase:             {:.1} us/step",
        total_bp_us as f64 / STEPS as f64
    );
    println!(
        "  avg narrowphase:            {:.1} us/step",
        total_np_us as f64 / STEPS as f64
    );
    println!(
        "  avg solver+integrate:       {:.1} us/step",
        total_solve_us as f64 / STEPS as f64
    );
    println!(
        "  last pairs / contacts:      {} / {}",
        snap.broadphase_pair_count, snap.contact_count
    );
    println!(
        "  active / sleeping bodies:   {} / {}",
        snap.active_body_count, snap.sleeping_body_count
    );
    println!("raycast 500 ({ray_hits} hits):       {ray_ms:.3} ms");
    println!("overlap 200 ({overlap_total} hits):    {overlap_ms:.3} ms");
    println!("remove {}:                   {remove_ms:.3} ms", N / 2);
    println!(
        "estimated_memory_bytes:       {} bytes ({:.2} KiB)",
        snap.estimated_memory_bytes,
        snap.estimated_memory_bytes as f64 / 1024.0
    );
}
