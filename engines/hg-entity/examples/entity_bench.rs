//! Reproducible benchmark harness for HG Entity Engine (sparse-set storage).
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

fn main() {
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

    let t2 = Instant::now();
    let mut sum = 0.0;
    for &id in &ids {
        world
            .with_component::<EntityTransform, _>(id, |t| {
                if let Some(tf) = t {
                    sum += tf.x;
                }
            })
            .unwrap();
    }
    let lookup_ms = t2.elapsed().as_secs_f64() * 1000.0;

    let t3 = Instant::now();
    let mut q1_count = 0usize;
    world
        .for_each_one::<EntityTransform>(|_, t| {
            sum += t.x;
            q1_count += 1;
        })
        .unwrap();
    let q1_ms = t3.elapsed().as_secs_f64() * 1000.0;

    let t4 = Instant::now();
    let mut q2_count = 0usize;
    world
        .for_each_two::<EntityTransform, EntityVelocity>(|_, t, v| {
            sum += t.x + v.vx;
            q2_count += 1;
        })
        .unwrap();
    let q2_ms = t4.elapsed().as_secs_f64() * 1000.0;

    let t5 = Instant::now();
    let mut qex_count = 0usize;
    world
        .for_each_two_without::<EntityTransform, EntityVelocity, Frozen>(|_, t, v| {
            sum += t.x + v.vz;
            qex_count += 1;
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
    let sys_10_ticks_ms = t6.elapsed().as_secs_f64() * 1000.0;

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

    println!("=== HG Entity Engine Benchmark (N={N}, release) ===");
    println!("spawn {N}:                  {create_ms:.3} ms");
    println!("insert 2.1*N components:    {insert_ms:.3} ms");
    println!("random lookup {N}:          {lookup_ms:.3} ms");
    println!("query_one ({q1_count}):          {q1_ms:.3} ms");
    println!("query_two ({q2_count}):          {q2_ms:.3} ms");
    println!("query_excl ({qex_count}):         {qex_ms:.3} ms");
    println!(
        "system 10 ticks (mut 2):    {sys_10_ticks_ms:.3} ms ({:.3} ms/tick)",
        sys_10_ticks_ms / 10.0
    );
    println!("destroy {}:                 {destroy_half_ms:.3} ms", N / 2);
    println!("reuse {}:                   {reuse_half_ms:.3} ms", N / 2);
    println!(
        "estimated_storage_bytes:    {est_bytes} bytes ({:.2} MiB)",
        est_bytes as f64 / (1024.0 * 1024.0)
    );
    println!("checksum (anti-DCE):        {sum:.1}");
}
