use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hg_core::{Engine, EngineConfig};
use hg_entity::{
    EntityAllocator, EntityEngineSubsystem, EntityError, EntityLifecycleState, EntityScheduler,
    EntitySystem, EntitySystemConfig, EntitySystemId, EntityTransform, EntityVelocity, EntityWorld,
    EntityWorldId, PhysicsBridge, SparseSet, WorldContextHook, ENTITY_ENGINE_SUBSYSTEM_ID,
};

#[derive(Debug, Clone, Copy, PartialEq)]
struct Health(i32);

#[derive(Debug, Clone, Copy, PartialEq)]
struct TagEnemy;

#[derive(Debug, Clone, Copy, PartialEq)]
struct TagFrozen;

// --- Entity Identity & Lifecycle Tests ---

#[test]
fn entity_lifecycle_create_activate_pending_destroy_recycle_and_stale_rejection() {
    let wid = EntityWorldId::from_raw(100);
    let mut alloc = EntityAllocator::new(wid, 4).unwrap();

    let e1 = alloc.create().unwrap();
    assert_eq!(alloc.state_of(e1).unwrap(), EntityLifecycleState::Created);
    assert!(alloc.is_alive(e1));
    assert!(!alloc.is_active(e1));

    alloc.activate(e1).unwrap();
    assert_eq!(alloc.state_of(e1).unwrap(), EntityLifecycleState::Active);
    assert!(alloc.is_active(e1));

    assert!(alloc.mark_pending_destroy(e1).unwrap());
    assert!(!alloc.mark_pending_destroy(e1).unwrap()); // idempotent
    assert_eq!(
        alloc.state_of(e1).unwrap(),
        EntityLifecycleState::PendingDestroy
    );

    let pending = alloc.take_pending_destroys();
    assert_eq!(pending, vec![e1]);
    alloc.destroy(e1).unwrap();
    assert!(!alloc.is_alive(e1));
    assert_eq!(alloc.state_of(e1), Err(EntityError::StaleEntity(e1)));
    assert_eq!(alloc.destroy(e1), Err(EntityError::StaleEntity(e1)));

    // Recycling reuses slot index 0 with bumped generation 2 (never aliases e1).
    let e2 = alloc.create().unwrap();
    assert_eq!(e2.index(), e1.index());
    assert_eq!(e2.generation().get(), e1.generation().get() + 1);
    assert_ne!(e2.packed_local_key(), e1.packed_local_key());
    assert_eq!(alloc.state_of(e1), Err(EntityError::StaleEntity(e1)));
    assert_eq!(alloc.state_of(e2).unwrap(), EntityLifecycleState::Created);
    assert_eq!(alloc.recycled_total(), 1);
}

#[test]
fn entity_handles_enforce_world_isolation_and_capacity_bounds() {
    let mut w1 = EntityWorld::with_capacity(EntityWorldId::from_raw(1), 2).unwrap();
    let mut w2 = EntityWorld::with_capacity(EntityWorldId::from_raw(2), 2).unwrap();
    w1.register_component::<Health>().unwrap();
    w2.register_component::<Health>().unwrap();

    let a = w1.spawn().unwrap();
    let _b = w1.spawn().unwrap();
    assert!(matches!(
        w1.spawn(),
        Err(EntityError::CapacityExceeded { limit: 2, .. })
    ));

    let err = w2.insert(a, Health(10)).unwrap_err();
    assert!(matches!(err, EntityError::WorldMismatch { .. }));
    assert!(matches!(
        w2.entity_state(a),
        Err(EntityError::WorldMismatch { .. })
    ));

    // Large entity count stress check (50,000 entities create + destroy + reuse).
    let mut big = EntityWorld::with_capacity(EntityWorldId::from_raw(3), 50_000).unwrap();
    big.register_component::<Health>().unwrap();
    let mut ids = Vec::with_capacity(50_000);
    for i in 0..50_000 {
        let id = big.spawn().unwrap();
        big.insert(id, Health(i)).unwrap();
        ids.push(id);
    }
    assert_eq!(
        big.diagnostics_snapshot(0, 0, vec![]).active_entities,
        50_000
    );
    for id in ids.drain(..25_000) {
        big.destroy_entity(id).unwrap();
    }
    assert_eq!(
        big.diagnostics_snapshot(0, 0, vec![]).active_entities,
        25_000
    );
    let reused = big.spawn().unwrap();
    assert_eq!(reused.generation(), NonZeroU32::new(2).unwrap());
}

// --- Component Storage Tests ---

#[test]
fn sparse_set_and_world_component_crud_and_cleanup() {
    let mut set = SparseSet::<i32>::new();
    assert_eq!(set.insert(5, 50), None);
    assert_eq!(set.insert(2, 20), None);
    assert_eq!(set.insert(9, 90), None);
    assert_eq!(set.insert(5, 55), Some(50)); // replace
    assert_eq!(set.get(5), Some(&55));
    assert_eq!(set.remove(2), Some(20)); // swap-remove updates sparse index for moved entry 9
    assert_eq!(set.get(2), None);
    assert_eq!(set.get(9), Some(&90));
    assert_eq!(set.dense_data().len(), 2);

    let mut world = EntityWorld::new();
    assert_eq!(world.register_component::<Health>(), Ok(()));
    assert!(matches!(
        world.register_component::<Health>(),
        Err(EntityError::ComponentAlreadyRegistered(_))
    ));
    let e = world.spawn().unwrap();
    assert!(matches!(
        world.insert(e, TagEnemy),
        Err(EntityError::UnregisteredComponent(_))
    ));
    assert_eq!(world.replace(e, Health(100)).unwrap(), None); // replace does not insert
    assert_eq!(world.insert(e, Health(100)).unwrap(), None);
    assert_eq!(world.replace(e, Health(75)).unwrap(), Some(Health(100)));
    assert_eq!(world.get_cloned::<Health>(e).unwrap(), Some(Health(75)));
    assert!(world.has::<Health>(e).unwrap());
    world.destroy_entity(e).unwrap();

    // Re-spawning reuses index 0, must NOT inherit old entity's Health.
    let e_new = world.spawn().unwrap();
    assert_eq!(e_new.index(), e.index());
    assert!(!world.has::<Health>(e_new).unwrap());
    assert_eq!(world.get_cloned::<Health>(e_new).unwrap(), None);
}

// --- Query System Tests ---

#[test]
fn queries_single_multi_mut_exclusion_empty_and_deferred_destroy() {
    let mut world = EntityWorld::new();
    world.register_component::<EntityTransform>().unwrap();
    world.register_component::<EntityVelocity>().unwrap();
    world.register_component::<TagFrozen>().unwrap();

    // Empty query succeeds cleanly.
    assert_eq!(world.for_each_one::<EntityTransform>(|_, _| {}).unwrap(), 0);

    let e1 = world.spawn().unwrap();
    world
        .insert(
            e1,
            EntityTransform {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
        )
        .unwrap();
    world
        .insert(
            e1,
            EntityVelocity {
                vx: 2.0,
                vy: 0.0,
                vz: -1.0,
            },
        )
        .unwrap();

    let e2 = world.spawn().unwrap();
    world
        .insert(
            e2,
            EntityTransform {
                x: 5.0,
                y: 0.0,
                z: 0.0,
            },
        )
        .unwrap();
    world
        .insert(
            e2,
            EntityVelocity {
                vx: 10.0,
                vy: 0.0,
                vz: 0.0,
            },
        )
        .unwrap();
    world.insert(e2, TagFrozen).unwrap();

    let e3 = world.create_entity().unwrap(); // Created (not yet Active) must be excluded from queries
    world.insert(e3, EntityTransform::default()).unwrap();

    // Single-component query returns only active entities (e1, e2).
    assert_eq!(world.for_each_one::<EntityTransform>(|_, _| {}).unwrap(), 2);

    // Exclusion query (Transform + Velocity - TagFrozen) hits only e1.
    let mut excluded = Vec::new();
    world
        .for_each_two_without::<EntityTransform, EntityVelocity, TagFrozen>(|id, _, _| {
            excluded.push(id);
        })
        .unwrap();
    assert_eq!(excluded, vec![e1]);

    // Mutable two-component query rejects A == B aliasing deterministically.
    assert!(matches!(
        world.for_each_two_mut::<EntityTransform, EntityTransform>(|_, _, _| {}),
        Err(EntityError::ComponentBorrowConflict(_))
    ));

    // Disjoint mutable query updates both e1 and e2 safely.
    world
        .for_each_two_mut::<EntityTransform, EntityVelocity>(|_, t, v| {
            t.x += v.vx;
            t.z += v.vz;
        })
        .unwrap();
    assert_eq!(
        world.get_cloned::<EntityTransform>(e1).unwrap().unwrap().x,
        2.0
    );
    assert_eq!(
        world.get_cloned::<EntityTransform>(e1).unwrap().unwrap().z,
        -1.0
    );

    // Deferred destruction hides entity from active queries immediately and cleans storage on flush.
    world.mark_pending_destroy(e1).unwrap();
    assert_eq!(world.for_each_one::<EntityTransform>(|_, _| {}).unwrap(), 1);
    assert_eq!(world.flush_pending_destroys().unwrap(), 1);
    assert_eq!(
        world.diagnostics_snapshot(0, 0, vec![]).destroyed_entities,
        1
    );
    assert!(!world.is_alive(e1));
}

// --- System Execution Tests ---

struct RecordingSystem {
    id: EntitySystemId,
    deps: &'static [EntitySystemId],
    priority: i32,
    log: Arc<Mutex<Vec<String>>>,
    fail_on_run: bool,
    fail_on_init: bool,
}

impl EntitySystem for RecordingSystem {
    fn id(&self) -> EntitySystemId {
        self.id
    }
    fn dependencies(&self) -> &'static [EntitySystemId] {
        self.deps
    }
    fn default_config(&self) -> EntitySystemConfig {
        EntitySystemConfig {
            enabled: true,
            priority: self.priority,
        }
    }
    fn init(&mut self, _world: &mut EntityWorld) -> hg_entity::EntityResult<()> {
        if self.fail_on_init {
            return Err(EntityError::InvalidConfig("boom init".to_owned()));
        }
        self.log.lock().unwrap().push(format!("init:{}", self.id));
        Ok(())
    }
    fn run(&mut self, _world: &mut EntityWorld, _dt: f32) -> hg_entity::EntityResult<()> {
        if self.fail_on_run {
            return Err(EntityError::InvalidConfig("boom run".to_owned()));
        }
        self.log.lock().unwrap().push(format!("run:{}", self.id));
        Ok(())
    }
    fn shutdown(&mut self, _world: &mut EntityWorld) -> hg_entity::EntityResult<()> {
        self.log
            .lock()
            .unwrap()
            .push(format!("shutdown:{}", self.id));
        Ok(())
    }
}

const SYS_A: EntitySystemId = EntitySystemId::new("sys_a");
const SYS_B: EntitySystemId = EntitySystemId::new("sys_b");
const SYS_C: EntitySystemId = EntitySystemId::new("sys_c");
const DEPS_B: &[EntitySystemId] = &[SYS_A];
const DEPS_C: &[EntitySystemId] = &[SYS_B];
const DEPS_CYCLE_A: &[EntitySystemId] = &[SYS_B];
const DEPS_CYCLE_B: &[EntitySystemId] = &[SYS_A];

#[test]
fn scheduler_ordering_enable_disable_error_propagation_cycles_and_reverse_teardown() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut world = EntityWorld::new();
    let mut sched = EntityScheduler::new();

    sched
        .register(RecordingSystem {
            id: SYS_C,
            deps: DEPS_C,
            priority: 1,
            log: log.clone(),
            fail_on_run: false,
            fail_on_init: false,
        })
        .unwrap();
    sched
        .register(RecordingSystem {
            id: SYS_A,
            deps: &[],
            priority: 10,
            log: log.clone(),
            fail_on_run: false,
            fail_on_init: false,
        })
        .unwrap();
    sched
        .register(RecordingSystem {
            id: SYS_B,
            deps: DEPS_B,
            priority: 5,
            log: log.clone(),
            fail_on_run: false,
            fail_on_init: false,
        })
        .unwrap();

    // Duplicate registration rejected.
    assert!(matches!(
        sched.register(RecordingSystem {
            id: SYS_A,
            deps: &[],
            priority: 0,
            log: log.clone(),
            fail_on_run: false,
            fail_on_init: false,
        }),
        Err(EntityError::DuplicateSystem(SYS_A))
    ));

    let order = sched.resolve_order().unwrap();
    assert_eq!(order, vec![SYS_A, SYS_B, SYS_C]);

    sched.init_all(&mut world).unwrap();
    sched.set_enabled(SYS_B, false).unwrap();
    assert!(!sched.is_enabled(SYS_B).unwrap());
    assert_eq!(sched.run_tick(&mut world, 0.016).unwrap(), 2);
    assert!(sched.shutdown_all(&mut world).is_empty());

    assert_eq!(
        *log.lock().unwrap(),
        vec![
            "init:sys_a",
            "init:sys_b",
            "init:sys_c",
            "run:sys_a",
            "run:sys_c",
            "shutdown:sys_c",
            "shutdown:sys_b",
            "shutdown:sys_a",
        ]
    );
    assert_eq!(sched.timing_snapshots().len(), 3);

    // Cycle detection.
    let mut cyc = EntityScheduler::new();
    cyc.register(RecordingSystem {
        id: SYS_A,
        deps: DEPS_CYCLE_A,
        priority: 0,
        log: log.clone(),
        fail_on_run: false,
        fail_on_init: false,
    })
    .unwrap();
    cyc.register(RecordingSystem {
        id: SYS_B,
        deps: DEPS_CYCLE_B,
        priority: 0,
        log: log.clone(),
        fail_on_run: false,
        fail_on_init: false,
    })
    .unwrap();
    assert!(matches!(
        cyc.resolve_order(),
        Err(EntityError::CircularSystemDependency(_))
    ));

    // Partial-init failure unwinds already-initialized systems in reverse order.
    let unwind_log = Arc::new(Mutex::new(Vec::new()));
    let mut unwind = EntityScheduler::new();
    unwind
        .register(RecordingSystem {
            id: SYS_A,
            deps: &[],
            priority: 0,
            log: unwind_log.clone(),
            fail_on_run: false,
            fail_on_init: false,
        })
        .unwrap();
    unwind
        .register(RecordingSystem {
            id: SYS_B,
            deps: DEPS_B,
            priority: 0,
            log: unwind_log.clone(),
            fail_on_run: false,
            fail_on_init: true,
        })
        .unwrap();
    assert!(matches!(
        unwind.init_all(&mut world),
        Err(EntityError::SystemFailed {
            system: SYS_B,
            phase: "init",
            ..
        })
    ));
    assert_eq!(
        *unwind_log.lock().unwrap(),
        vec!["init:sys_a", "shutdown:sys_a"]
    );
}

// --- HG Core, World Hook & Physics Bridge Integration Test ---

struct MotionIntegrationSystem;
impl EntitySystem for MotionIntegrationSystem {
    fn id(&self) -> EntitySystemId {
        EntitySystemId::new("motion_integration")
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

struct MockPhysicsBridge {
    synced_ticks: Arc<Mutex<u64>>,
}
impl PhysicsBridge for MockPhysicsBridge {
    fn sync_to_physics(
        &mut self,
        _world: &EntityWorld,
        _dt_secs: f32,
    ) -> hg_entity::EntityResult<()> {
        Ok(())
    }
    fn sync_from_physics(&mut self, world: &mut EntityWorld) -> hg_entity::EntityResult<()> {
        world.for_each_one_mut::<EntityTransform>(|_, t| {
            // Simple floor clamp simulating physics constraint response.
            if t.y < 0.0 {
                t.y = 0.0;
            }
        })?;
        *self.synced_ticks.lock().unwrap() += 1;
        Ok(())
    }
}

struct MockWorldHook {
    world_id: EntityWorldId,
    events: Arc<Mutex<Vec<&'static str>>>,
}
impl WorldContextHook for MockWorldHook {
    fn world_id(&self) -> EntityWorldId {
        self.world_id
    }
    fn on_world_initialized(&mut self, _world: &EntityWorld) -> hg_entity::EntityResult<()> {
        self.events.lock().unwrap().push("world_init");
        Ok(())
    }
    fn on_world_ticked(
        &mut self,
        _world: &EntityWorld,
        _dt_secs: f32,
    ) -> hg_entity::EntityResult<()> {
        self.events.lock().unwrap().push("world_tick");
        Ok(())
    }
    fn on_world_closing(&mut self, _world: &EntityWorld) {
        self.events.lock().unwrap().push("world_close");
    }
}

#[test]
fn mounts_inside_hg_core_engine_with_world_hook_physics_bridge_and_json_diagnostics() {
    let mut world = EntityWorld::new();
    let wid = world.world_id();
    world.register_component::<EntityTransform>().unwrap();
    world.register_component::<EntityVelocity>().unwrap();
    let e = world.spawn().unwrap();
    world
        .insert(
            e,
            EntityTransform {
                x: 0.0,
                y: 0.5,
                z: 0.0,
            },
        )
        .unwrap();
    world
        .insert(
            e,
            EntityVelocity {
                vx: 10.0,
                vy: -20.0,
                vz: 0.0,
            },
        )
        .unwrap();

    let mut sched = EntityScheduler::new();
    sched.register(MotionIntegrationSystem).unwrap();

    let synced = Arc::new(Mutex::new(0u64));
    let world_events = Arc::new(Mutex::new(Vec::new()));
    let mut sub = EntityEngineSubsystem::new(world, sched);
    sub.set_physics_bridge(Box::new(MockPhysicsBridge {
        synced_ticks: synced.clone(),
    }));
    sub.set_world_hook(Box::new(MockWorldHook {
        world_id: wid,
        events: world_events.clone(),
    }));

    let mut engine = Engine::builder(EngineConfig::default())
        .unwrap()
        .register_subsystem(sub)
        .unwrap()
        .build()
        .unwrap();
    engine
        .register_budget_subsystem(
            ENTITY_ENGINE_SUBSYSTEM_ID,
            hg_core::SubsystemBudgetLimit {
                soft_limit_bytes: 1024 * 1024,
                hard_limit_bytes: 4 * 1024 * 1024,
            },
        )
        .unwrap();
    engine.initialize().unwrap();
    engine.start().unwrap();
    let _ = engine.step_frame(Duration::from_millis(50)).unwrap();

    let snap = engine
        .subsystems()
        .get::<EntityEngineSubsystem>()
        .unwrap()
        .diagnostics_snapshot();
    let json = serde_json::to_string(&snap).unwrap();
    let roundtrip: hg_entity::EntityDiagnosticsSnapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(roundtrip.active_entities, 1);
    assert_eq!(roundtrip.system_count, 1);

    let budget_after_tick = engine.memory().report();
    let entity_budget = budget_after_tick
        .subsystems
        .iter()
        .find(|s| s.subsystem == ENTITY_ENGINE_SUBSYSTEM_ID.as_str())
        .expect("entity subsystem budget present");
    assert!(entity_budget.used_bytes > 0);

    let metrics = engine.diagnostics().registry().snapshot();
    let active_metric = metrics
        .iter()
        .find(|m| m.name == "hg.entity.active_entities")
        .expect("hg.entity.active_entities gauge registered");
    assert_eq!(active_metric.value, 1.0);
    assert!(metrics
        .iter()
        .any(|m| m.name == "hg.entity.estimated_storage_bytes" && m.value > 0.0));
    assert!(metrics.iter().any(|m| m.name == "hg.entity.last_tick_us"));

    let tf = engine
        .subsystems()
        .get::<EntityEngineSubsystem>()
        .unwrap()
        .world()
        .get_cloned::<EntityTransform>(e)
        .unwrap()
        .unwrap();
    assert!(tf.x > 0.0);
    assert_eq!(tf.y, 0.0); // clamped by PhysicsBridge
    assert!(*synced.lock().unwrap() >= 1);

    engine.shutdown().unwrap();
    let budget_after_shutdown = engine.memory().report();
    let entity_budget_after = budget_after_shutdown
        .subsystems
        .iter()
        .find(|s| s.subsystem == ENTITY_ENGINE_SUBSYSTEM_ID.as_str())
        .expect("entity subsystem budget present");
    assert_eq!(entity_budget_after.used_bytes, 0);
    let evs = world_events.lock().unwrap().clone();
    assert!(evs.contains(&"world_init"));
    assert!(evs.contains(&"world_tick"));
    assert!(evs.contains(&"world_close"));
}

#[test]
fn parallel_batches_respects_read_write_conflicts_and_asymmetric_exclusion() {
    use hg_entity::SystemAccess;

    #[derive(Clone, Copy)]
    struct CompA;
    #[derive(Clone, Copy)]
    struct CompB;
    #[derive(Clone, Copy)]
    struct CompC;

    struct ReadWriteA;
    impl EntitySystem for ReadWriteA {
        fn id(&self) -> EntitySystemId {
            EntitySystemId::new("rw_a")
        }
        fn access(&self) -> SystemAccess {
            SystemAccess::empty().write::<CompA>()
        }
        fn run(&mut self, _: &mut EntityWorld, _: f32) -> hg_entity::EntityResult<()> {
            Ok(())
        }
    }

    struct WriteB;
    impl EntitySystem for WriteB {
        fn id(&self) -> EntitySystemId {
            EntitySystemId::new("w_b")
        }
        fn access(&self) -> SystemAccess {
            SystemAccess::empty().write::<CompB>()
        }
        fn run(&mut self, _: &mut EntityWorld, _: f32) -> hg_entity::EntityResult<()> {
            Ok(())
        }
    }

    struct ReadA;
    impl EntitySystem for ReadA {
        fn id(&self) -> EntitySystemId {
            EntitySystemId::new("r_a")
        }
        fn access(&self) -> SystemAccess {
            SystemAccess::empty().read::<CompA>()
        }
        fn run(&mut self, _: &mut EntityWorld, _: f32) -> hg_entity::EntityResult<()> {
            Ok(())
        }
    }

    struct ExclusiveSys;
    impl EntitySystem for ExclusiveSys {
        fn id(&self) -> EntitySystemId {
            EntitySystemId::new("excl")
        }
        fn run(&mut self, _: &mut EntityWorld, _: f32) -> hg_entity::EntityResult<()> {
            Ok(())
        }
    }

    let mut sched = EntityScheduler::new();
    sched.register(ReadWriteA).unwrap();
    sched.register(WriteB).unwrap();
    sched.register(ReadA).unwrap();
    sched.register(ExclusiveSys).unwrap();

    let batches = sched.parallel_batches().unwrap();
    // Lexicographical order: excl (batch 0), r_a + w_b (batch 1, disjoint), rw_a (batch 2, conflicts with r_a).
    assert!(batches.iter().any(
        |b| b.contains(&EntitySystemId::new("r_a")) && b.contains(&EntitySystemId::new("w_b"))
    ));
    assert!(batches.iter().any(|b| b == &[EntitySystemId::new("excl")]));
    assert!(!batches.iter().any(
        |b| b.contains(&EntitySystemId::new("rw_a")) && b.contains(&EntitySystemId::new("r_a"))
    ));

    // Asymmetric exclusion query (|A| > |B|) picks smaller dense set B without losing accuracy.
    let mut world = EntityWorld::new();
    world.register_component::<CompA>().unwrap();
    world.register_component::<CompB>().unwrap();
    world.register_component::<CompC>().unwrap();
    for i in 0..20 {
        let e = world.spawn().unwrap();
        world.insert(e, CompA).unwrap();
        if i < 4 {
            world.insert(e, CompB).unwrap();
        }
        if i == 2 {
            world.insert(e, CompC).unwrap();
        }
    }
    let count = world
        .for_each_two_without::<CompA, CompB, CompC>(|_, _, _| {})
        .unwrap();
    assert_eq!(count, 3);
}
