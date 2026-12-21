//! Cross-workstream integration and soak tests for `hg-core`.

use std::any::Any;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hg_core::{
    BudgetConfig, BudgetEvent, BudgetEventKind, Engine, EngineConfig, EngineError, EngineHealth,
    EngineResult, EngineState, LifecycleEvent, LoopConfig, OverflowPolicy, ResourceStore,
    Subsystem, SubsystemBudgetLimit, SubsystemContext, SubsystemDescriptor, SubsystemId,
    TaskOutcome, WorkerPoolConfig,
};

const ID_CORE: SubsystemId = SubsystemId::new("core_sim");
const ID_RENDER: SubsystemId = SubsystemId::new("render_stub");
const ID_AUDIO: SubsystemId = SubsystemId::new("audio_stub");

type EventLog = Arc<Mutex<Vec<String>>>;

macro_rules! define_stub {
    ($name:ident, $id:expr, $deps:expr, $prio:expr) => {
        struct $name {
            log: EventLog,
            fixed_ticks: u64,
            frame_updates: u64,
            fail_init: bool,
        }

        impl $name {
            fn new(log: EventLog) -> Self {
                Self {
                    log,
                    fixed_ticks: 0,
                    frame_updates: 0,
                    fail_init: false,
                }
            }
        }

        impl Subsystem for $name {
            fn descriptor(&self) -> SubsystemDescriptor {
                SubsystemDescriptor {
                    id: $id,
                    dependencies: $deps,
                    update_priority: $prio,
                }
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }
            fn init(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
                if self.fail_init {
                    return Err(EngineError::Failed {
                        message: format!("{} init failed", $id),
                    });
                }
                self.log.lock().unwrap().push(format!("init:{}", $id));
                Ok(())
            }
            fn start(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
                self.log.lock().unwrap().push(format!("start:{}", $id));
                Ok(())
            }
            fn fixed_update(
                &mut self,
                _ctx: &mut SubsystemContext<'_>,
                _dt: Duration,
            ) -> EngineResult<()> {
                self.fixed_ticks += 1;
                Ok(())
            }
            fn frame_update(
                &mut self,
                _ctx: &mut SubsystemContext<'_>,
                _alpha: f64,
            ) -> EngineResult<()> {
                self.frame_updates += 1;
                Ok(())
            }
            fn pause(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
                self.log.lock().unwrap().push(format!("pause:{}", $id));
                Ok(())
            }
            fn resume(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
                self.log.lock().unwrap().push(format!("resume:{}", $id));
                Ok(())
            }
            fn shutdown(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
                self.log.lock().unwrap().push(format!("shutdown:{}", $id));
                Ok(())
            }
        }
    };
}

define_stub!(CoreSimSubsystem, ID_CORE, &[], 0);
define_stub!(RenderStubSubsystem, ID_RENDER, &[ID_CORE], 1);
define_stub!(AudioStubSubsystem, ID_AUDIO, &[ID_CORE], 2);

#[derive(Debug)]
struct SimPulse(u32);

#[test]
fn full_engine_lifecycle_loop_events_workers_resources_memory_and_diagnostics() {
    let log = EventLog::default();
    let mut sub_budgets = HashMap::new();
    sub_budgets.insert(
        "core_sim".to_owned(),
        SubsystemBudgetLimit {
            soft_limit_bytes: 128,
            hard_limit_bytes: 256,
        },
    );

    let mut engine = Engine::builder(EngineConfig {
        name: "integration-test".to_owned(),
        ..EngineConfig::default()
    })
    .unwrap()
    .with_loop_config(LoopConfig {
        fixed_tick_hz: 100,
        max_frame_dt_ms: 250,
        max_steps_per_frame: 5,
        target_frame_hz: None,
    })
    .with_worker_pool_config(WorkerPoolConfig {
        worker_count: Some(2),
        queue_capacity: 32,
        ..WorkerPoolConfig::default()
    })
    .with_budget_config(BudgetConfig {
        global_hard_limit_bytes: 512,
        global_soft_ratio: 0.85,
        subsystems: sub_budgets,
    })
    .with_event_bus(64, OverflowPolicy::DropOldest)
    .register_subsystem(CoreSimSubsystem::new(log.clone()))
    .unwrap()
    .register_subsystem(RenderStubSubsystem::new(log.clone()))
    .unwrap()
    .build()
    .unwrap();

    let lifecycle_reader = engine.events().subscribe::<LifecycleEvent>();
    let budget_reader = engine.events().subscribe::<BudgetEvent>();
    let pulse_reader = engine.events().subscribe::<SimPulse>();

    assert_eq!(engine.state(), EngineState::Created);
    engine.initialize().unwrap();
    assert_eq!(engine.state(), EngineState::Initialized);
    engine.start().unwrap();
    assert_eq!(engine.state(), EngineState::Running);

    // Execute 1,000 deterministic ticks (10ms each at 100 Hz).
    for i in 0..1000 {
        let rep = engine.step_frame(Duration::from_millis(10)).unwrap();
        assert_eq!(rep.steps, 1);
        if i % 100 == 0 {
            engine.events().publish(SimPulse(i)).unwrap();
        }
    }
    assert_eq!(engine.engine_loop().stats().tick_index, 1000);

    // Pause freezes simulation time; resume produces no spike.
    engine.pause().unwrap();
    assert_eq!(engine.state(), EngineState::Paused);
    let paused = engine.step_frame(Duration::from_secs(5)).unwrap();
    assert!(paused.paused);
    assert_eq!(paused.steps, 0);
    engine.resume().unwrap();
    assert_eq!(engine.state(), EngineState::Running);

    // Submit worker task while running.
    let worker_handle = engine.workers().try_submit(|_| 123u32).unwrap();
    assert_eq!(worker_handle.wait(), TaskOutcome::Completed(123));

    // Register a resource under the engine's MemoryBudgetManager.
    let mut store = ResourceStore::<Vec<u8>>::new(ID_CORE, 8);
    let res_id = store
        .register(
            Some("mesh/cube".into()),
            "mesh",
            vec![1u8; 160],
            160,
            1000,
            engine.memory().as_ref(),
        )
        .unwrap();
    assert_eq!(engine.memory().report().global_used_bytes, 160);
    let budget_ev = budget_reader.try_recv().unwrap();
    assert_eq!(budget_ev.kind, BudgetEventKind::SoftLimitReached);

    // Capture full serializable diagnostic snapshot.
    let snap = engine.diagnostics_snapshot_with_resources(vec![store.stats()]);
    assert_eq!(snap.engine_state, EngineState::Running);
    assert_eq!(snap.health, EngineHealth::Healthy);
    assert_eq!(snap.frame_stats.tick_index, 1000);
    assert_eq!(snap.worker_pool.completed, 1);
    assert_eq!(snap.memory.global_used_bytes, 160);
    assert_eq!(snap.resources.len(), 1);
    let json = serde_json::to_string(&snap).expect("serialize snapshot");
    assert!(json.contains("frameStats"));

    let mut pulses = Vec::new();
    pulse_reader.drain_into(&mut pulses);
    assert_eq!(pulses.len(), 10);
    assert_eq!(pulses[0].0, 0);
    assert_eq!(pulses[9].0, 900);

    // Drain resources and shut down cleanly.
    store.remove(res_id, engine.memory().as_ref()).unwrap();
    assert_eq!(engine.memory().report().global_used_bytes, 0);

    engine.shutdown().unwrap();
    engine.shutdown().unwrap(); // idempotent
    assert_eq!(engine.state(), EngineState::Stopped);

    let mut lc_events = Vec::new();
    lifecycle_reader.drain_into(&mut lc_events);
    assert!(lc_events.len() >= 4);

    let recorded = log.lock().unwrap().clone();
    assert_eq!(
        recorded,
        vec![
            "init:core_sim",
            "init:render_stub",
            "start:core_sim",
            "start:render_stub",
            "pause:render_stub",
            "pause:core_sim",
            "resume:core_sim",
            "resume:render_stub",
            "shutdown:render_stub",
            "shutdown:core_sim",
        ]
    );
}

#[test]
fn partial_init_failure_transitions_to_failed_and_unwinds_safely() {
    let log = EventLog::default();
    let mut failing_render = RenderStubSubsystem::new(log.clone());
    failing_render.fail_init = true;

    let mut engine = Engine::builder(EngineConfig::default())
        .unwrap()
        .with_worker_pool_config(WorkerPoolConfig {
            worker_count: Some(1),
            ..WorkerPoolConfig::default()
        })
        .register_subsystem(CoreSimSubsystem::new(log.clone()))
        .unwrap()
        .register_subsystem(failing_render)
        .unwrap()
        .build()
        .unwrap();

    assert!(engine.initialize().is_err());
    assert_eq!(engine.state(), EngineState::Failed);
    let snap = engine.diagnostics_snapshot();
    assert_eq!(snap.health, EngineHealth::Unhealthy);
    assert!(!snap.recent_errors.is_empty());

    engine.shutdown().unwrap();
    assert_eq!(engine.state(), EngineState::Stopped);

    let recorded = log.lock().unwrap().clone();
    assert_eq!(recorded, vec!["init:core_sim", "shutdown:core_sim"]);
}

#[test]
fn headless_soak_10k_ticks_with_three_subsystems() {
    let log = EventLog::default();
    let mut engine = Engine::builder(EngineConfig::default())
        .unwrap()
        .with_loop_config(LoopConfig {
            fixed_tick_hz: 60,
            max_frame_dt_ms: 250,
            max_steps_per_frame: 5,
            target_frame_hz: None,
        })
        .with_worker_pool_config(WorkerPoolConfig {
            worker_count: Some(1),
            ..WorkerPoolConfig::default()
        })
        .register_subsystem(CoreSimSubsystem::new(log.clone()))
        .unwrap()
        .register_subsystem(RenderStubSubsystem::new(log.clone()))
        .unwrap()
        .register_subsystem(AudioStubSubsystem::new(log))
        .unwrap()
        .build()
        .unwrap();

    engine.initialize().unwrap();
    engine.start().unwrap();

    let fixed_dt = engine.engine_loop().fixed_dt();
    for _ in 0..10_000 {
        let rep = engine.step_frame(fixed_dt).unwrap();
        assert_eq!(rep.dropped_ticks, 0);
        assert!(!rep.clamped);
    }

    let snap = engine.diagnostics_snapshot();
    assert_eq!(snap.frame_stats.tick_index, 10_000);
    assert_eq!(snap.frame_stats.total_dropped_ticks, 0);
    assert_eq!(snap.health, EngineHealth::Healthy);
    engine.shutdown().unwrap();
}

#[test]
fn dynamic_budget_subsystem_gauge_and_per_subsystem_timings_appear_in_snapshot() {
    let log = EventLog::default();
    let mut engine = Engine::builder(EngineConfig::default())
        .unwrap()
        .with_loop_config(LoopConfig {
            fixed_tick_hz: 100,
            ..LoopConfig::default()
        })
        .with_worker_pool_config(WorkerPoolConfig {
            worker_count: Some(1),
            ..WorkerPoolConfig::default()
        })
        .register_subsystem(CoreSimSubsystem::new(log.clone()))
        .unwrap()
        .register_subsystem(RenderStubSubsystem::new(log))
        .unwrap()
        .build()
        .unwrap();

    // M-1: Dynamically register budget subsystem bound to engine's Registry.
    engine
        .register_budget_subsystem(
            ID_AUDIO,
            SubsystemBudgetLimit {
                soft_limit_bytes: 512,
                hard_limit_bytes: 1024,
            },
        )
        .unwrap();
    let _tok = engine.memory().try_reserve(ID_AUDIO, 128).unwrap();

    engine.initialize().unwrap();
    engine.start().unwrap();
    engine.step_frame(Duration::from_millis(10)).unwrap();

    let snap = engine.diagnostics_snapshot();
    // M-1 assertion: dynamic gauge visible in DiagnosticSnapshot::counters.
    let audio_gauge = snap.counters.iter().find(|c| {
        c.name == "hg.core.memory.subsystem_used_bytes"
            && c.labels
                .iter()
                .any(|(k, v)| k == "subsystem" && v == "audio_stub")
    });
    assert_eq!(audio_gauge.map(|g| g.value), Some(128.0));

    // M-2 assertion: per-subsystem timings populated automatically by step_frame.
    assert_eq!(snap.subsystems.len(), 2);
    assert_eq!(snap.subsystems[0].id, "core_sim");
    assert_eq!(snap.subsystems[1].id, "render_stub");
    assert!(snap.subsystems[0].fixed_summary.is_some());
    assert!(snap.subsystems[0].frame_summary.is_some());

    engine.shutdown().unwrap();
}

#[test]
fn rich_subsystem_context_exposes_all_engine_services() {
    struct ContextUser;
    #[derive(Debug)]
    struct ContextPing;

    impl Subsystem for ContextUser {
        fn descriptor(&self) -> SubsystemDescriptor {
            SubsystemDescriptor {
                id: SubsystemId::new("ctx_user"),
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
        fn init(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
            ctx.events.expect("events").publish(ContextPing)?;
            let h = ctx.workers.expect("workers").try_submit(|_| 7u32)?;
            assert_eq!(h.wait(), TaskOutcome::Completed(7));
            ctx.memory
                .expect("memory")
                .try_reserve_raw(SubsystemId::new("ctx_user"), 64)?;
            ctx.diagnostics
                .as_deref_mut()
                .expect("diagnostics")
                .registry()
                .counter("hg.test.ctx_init", &[])
                .add(1);
            Ok(())
        }
        fn shutdown(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
            if let Some(mem) = ctx.memory {
                mem.release_raw(SubsystemId::new("ctx_user"), 64);
            }
            Ok(())
        }
    }

    let mut budgets = HashMap::new();
    budgets.insert(
        "ctx_user".to_owned(),
        SubsystemBudgetLimit {
            soft_limit_bytes: 128,
            hard_limit_bytes: 256,
        },
    );

    let mut engine = Engine::builder(EngineConfig::default())
        .unwrap()
        .with_worker_pool_config(WorkerPoolConfig {
            worker_count: Some(1),
            ..WorkerPoolConfig::default()
        })
        .with_budget_config(BudgetConfig {
            global_hard_limit_bytes: 1024,
            global_soft_ratio: 0.85,
            subsystems: budgets,
        })
        .register_subsystem(ContextUser)
        .unwrap()
        .build()
        .unwrap();

    let reader = engine.events().subscribe::<ContextPing>();
    engine.initialize().unwrap();
    assert!(reader.try_recv().is_some());
    assert_eq!(engine.memory().report().global_used_bytes, 64);
    assert!(engine
        .diagnostics_snapshot()
        .counters
        .iter()
        .any(|c| c.name == "hg.test.ctx_init" && c.value == 1.0));

    engine.shutdown().unwrap();
    assert_eq!(engine.memory().report().global_used_bytes, 0);
}
