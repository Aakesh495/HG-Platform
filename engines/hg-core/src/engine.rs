//! High-level [`Engine`] façade and [`EngineBuilder`] composing all Phase 2 workstreams.
//!
//! Coordinates:
//! - [`EngineLifecycle`] — explicit state machine & idempotent shutdown.
//! - [`SubsystemRegistry`] — deterministic dependency resolution & reverse teardown.
//! - [`EngineLoop`] — allocation-free fixed-timestep clock.
//! - [`EventBus`] — typed bounded pub/sub channels.
//! - [`WorkerPool`] — bounded multi-threaded CPU pool with panic isolation.
//! - [`MemoryBudgetManager`] — atomic per-subsystem logical byte budgets.
//! - [`EngineDiagnostics`] — unified telemetry snapshots reusing `hg-performance`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::config::EngineConfig;
use crate::diagnostics::{
    DiagnosticInputs, DiagnosticSnapshot, EngineDiagnostics, DEFAULT_ERROR_RING_CAPACITY,
    DEFAULT_SLOW_THRESHOLD_MS,
};
use crate::engine_loop::{EngineLoop, FrameStepReport, LoopConfig};
use crate::error::{EngineError, EngineResult};
use crate::events::{EventBus, OverflowPolicy, DEFAULT_EVENT_CHANNEL_CAPACITY};
use crate::lifecycle::{EngineLifecycle, EngineState};
use crate::memory::{BudgetConfig, MemoryBudgetManager, SubsystemBudgetLimit};
use crate::resources::ResourceStoreStats;
use crate::subsystem::{Subsystem, SubsystemContext, SubsystemId, SubsystemRegistry};
use crate::worker_pool::{WorkerPool, WorkerPoolConfig};
use hg_performance::SlowSpan;

/// Builder for assembling and validating an [`Engine`] instance.
pub struct EngineBuilder {
    config: EngineConfig,
    loop_config: LoopConfig,
    worker_config: WorkerPoolConfig,
    budget_config: BudgetConfig,
    event_capacity: usize,
    event_policy: OverflowPolicy,
    slow_threshold_ms: f32,
    error_history_capacity: usize,
    subsystems: SubsystemRegistry,
}

impl EngineBuilder {
    fn new(config: EngineConfig) -> EngineResult<Self> {
        config.validate()?;
        Ok(Self {
            config,
            loop_config: LoopConfig::default(),
            worker_config: WorkerPoolConfig::default(),
            budget_config: BudgetConfig::default(),
            event_capacity: DEFAULT_EVENT_CHANNEL_CAPACITY,
            event_policy: OverflowPolicy::DropOldest,
            slow_threshold_ms: DEFAULT_SLOW_THRESHOLD_MS,
            error_history_capacity: DEFAULT_ERROR_RING_CAPACITY,
            subsystems: SubsystemRegistry::new(),
        })
    }

    /// Overrides the fixed-timestep loop configuration.
    pub fn with_loop_config(mut self, loop_config: LoopConfig) -> Self {
        self.loop_config = loop_config;
        self
    }

    /// Overrides the bounded worker pool configuration.
    pub fn with_worker_pool_config(mut self, worker_config: WorkerPoolConfig) -> Self {
        self.worker_config = worker_config;
        self
    }

    /// Overrides the logical memory budget configuration.
    pub fn with_budget_config(mut self, budget_config: BudgetConfig) -> Self {
        self.budget_config = budget_config;
        self
    }

    /// Overrides default event bus capacity and overflow policy.
    pub fn with_event_bus(mut self, default_capacity: usize, policy: OverflowPolicy) -> Self {
        self.event_capacity = default_capacity;
        self.event_policy = policy;
        self
    }

    /// Overrides the diagnostics slow-event threshold in milliseconds.
    pub fn with_slow_threshold_ms(mut self, threshold_ms: f32) -> Self {
        self.slow_threshold_ms = threshold_ms;
        self
    }

    /// Overrides the diagnostics bounded error ring capacity.
    pub fn with_error_history_capacity(mut self, capacity: usize) -> Self {
        self.error_history_capacity = capacity;
        self
    }

    /// Registers a subsystem to be managed by the engine.
    pub fn register_subsystem<S: Subsystem>(mut self, subsystem: S) -> EngineResult<Self> {
        self.subsystems.register(subsystem)?;
        Ok(self)
    }

    /// Validates all component configurations and constructs the [`Engine`].
    pub fn build(self) -> EngineResult<Engine> {
        self.config.validate()?;
        self.loop_config.validate()?;
        self.worker_config.validate()?;
        self.budget_config.validate()?;

        let events = Arc::new(EventBus::try_new(self.event_capacity, self.event_policy)?);
        let diagnostics =
            EngineDiagnostics::new(self.slow_threshold_ms, self.error_history_capacity);
        let memory = Arc::new(MemoryBudgetManager::new(
            self.budget_config,
            diagnostics.registry(),
        )?);
        memory.attach_event_bus(Arc::clone(&events));

        let workers = WorkerPool::new(self.worker_config, diagnostics.registry())?;
        let engine_loop = EngineLoop::new(self.loop_config)?;
        let lifecycle = EngineLifecycle::new(&self.config)?;

        Ok(Engine {
            lifecycle,
            subsystems: self.subsystems,
            engine_loop,
            events,
            workers,
            memory,
            diagnostics,
            span_scratch: Vec::new(),
        })
    }
}

/// Top-level HG Core Engine orchestrator owning all Phase 2 subsystems.
pub struct Engine {
    lifecycle: EngineLifecycle,
    subsystems: SubsystemRegistry,
    engine_loop: EngineLoop,
    events: Arc<EventBus>,
    workers: WorkerPool,
    memory: Arc<MemoryBudgetManager>,
    diagnostics: EngineDiagnostics,
    span_scratch: Vec<(SubsystemId, f32)>,
}

impl Engine {
    /// Creates an [`EngineBuilder`] starting from a validated [`EngineConfig`].
    pub fn builder(config: EngineConfig) -> EngineResult<EngineBuilder> {
        EngineBuilder::new(config)
    }

    /// Returns the current [`EngineState`].
    pub fn state(&self) -> EngineState {
        self.lifecycle.state()
    }

    /// Returns an immutable reference to the lifecycle state machine.
    pub fn lifecycle(&self) -> &EngineLifecycle {
        &self.lifecycle
    }

    /// Returns an immutable reference to the subsystem registry.
    pub fn subsystems(&self) -> &SubsystemRegistry {
        &self.subsystems
    }

    /// Returns a mutable reference to the subsystem registry.
    pub fn subsystems_mut(&mut self) -> &mut SubsystemRegistry {
        &mut self.subsystems
    }

    /// Returns a shared handle to the typed [`EventBus`].
    pub fn events(&self) -> &Arc<EventBus> {
        &self.events
    }

    /// Returns an immutable reference to the [`WorkerPool`].
    pub fn workers(&self) -> &WorkerPool {
        &self.workers
    }

    /// Returns a shared handle to the [`MemoryBudgetManager`].
    pub fn memory(&self) -> &Arc<MemoryBudgetManager> {
        &self.memory
    }

    /// Dynamically registers a subsystem memory budget limit bound to this engine's `Registry`.
    pub fn register_budget_subsystem(
        &self,
        id: SubsystemId,
        limit: SubsystemBudgetLimit,
    ) -> EngineResult<()> {
        self.memory
            .register_subsystem_with_metrics(id, limit, Some(self.diagnostics.registry()))
    }

    /// Returns an immutable reference to [`EngineDiagnostics`].
    pub fn diagnostics(&self) -> &EngineDiagnostics {
        &self.diagnostics
    }

    /// Returns a mutable reference to [`EngineDiagnostics`].
    pub fn diagnostics_mut(&mut self) -> &mut EngineDiagnostics {
        &mut self.diagnostics
    }

    /// Returns an immutable reference to the [`EngineLoop`].
    pub fn engine_loop(&self) -> &EngineLoop {
        &self.engine_loop
    }

    /// Initializes the engine and all registered subsystems in dependency order.
    pub fn initialize(&mut self) -> EngineResult<()> {
        self.lifecycle.begin_initialize()?;
        let stats = self.engine_loop.stats();
        let mut ctx = SubsystemContext::with_services(
            stats.tick_index,
            stats.frame_index,
            &self.events,
            &self.workers,
            &self.memory,
            &mut self.diagnostics,
        );
        if let Err(err) = self.subsystems.init_all(&mut ctx) {
            let msg = err.to_string();
            self.diagnostics.record_error("initialize", msg.clone());
            let _ = self.lifecycle.fail(msg);
            return Err(err);
        }
        self.lifecycle.finish_initialize()?;
        if let Some(ev) = self.lifecycle.history().back().cloned() {
            let _ = self.events.publish(ev);
        }
        Ok(())
    }

    /// Starts the engine loop and all registered subsystems in dependency order.
    pub fn start(&mut self) -> EngineResult<()> {
        self.lifecycle.begin_start()?;
        let stats = self.engine_loop.stats();
        let mut ctx = SubsystemContext::with_services(
            stats.tick_index,
            stats.frame_index,
            &self.events,
            &self.workers,
            &self.memory,
            &mut self.diagnostics,
        );
        if let Err(err) = self.subsystems.start_all(&mut ctx) {
            let msg = err.to_string();
            self.diagnostics.record_error("start", msg.clone());
            let _ = self.lifecycle.fail(msg);
            return Err(err);
        }
        self.engine_loop.start();
        self.lifecycle.finish_start()?;
        if let Some(ev) = self.lifecycle.history().back().cloned() {
            let _ = self.events.publish(ev);
        }
        Ok(())
    }

    /// Pauses the engine loop and all started subsystems in reverse dependency order.
    ///
    /// Idempotent when already [`EngineState::Paused`].
    pub fn pause(&mut self) -> EngineResult<()> {
        let changed = self.lifecycle.pause()?;
        if changed {
            self.engine_loop.pause();
            let stats = self.engine_loop.stats();
            let mut ctx = SubsystemContext::with_services(
                stats.tick_index,
                stats.frame_index,
                &self.events,
                &self.workers,
                &self.memory,
                &mut self.diagnostics,
            );
            if let Err(err) = self.subsystems.pause_all(&mut ctx) {
                self.diagnostics.record_error("pause", err.to_string());
                return Err(err);
            }
            if let Some(ev) = self.lifecycle.history().back().cloned() {
                let _ = self.events.publish(ev);
            }
        }
        Ok(())
    }

    /// Resumes the engine loop and all started subsystems in forward dependency order.
    ///
    /// Idempotent when already [`EngineState::Running`].
    pub fn resume(&mut self) -> EngineResult<()> {
        let changed = self.lifecycle.resume()?;
        if changed {
            let stats = self.engine_loop.stats();
            let mut ctx = SubsystemContext::with_services(
                stats.tick_index,
                stats.frame_index,
                &self.events,
                &self.workers,
                &self.memory,
                &mut self.diagnostics,
            );
            if let Err(err) = self.subsystems.resume_all(&mut ctx) {
                self.diagnostics.record_error("resume", err.to_string());
                return Err(err);
            }
            self.engine_loop.resume();
            if let Some(ev) = self.lifecycle.history().back().cloned() {
                let _ = self.events.publish(ev);
            }
        }
        Ok(())
    }

    /// Deterministically advances the engine by `wall_dt`, running fixed and frame updates.
    pub fn step_frame(&mut self, wall_dt: Duration) -> EngineResult<FrameStepReport> {
        if !self.state().is_active() {
            return Err(EngineError::InvalidTransition {
                from: self.state(),
                to: EngineState::Running,
            });
        }

        let frame_start = Instant::now();
        let report = self.engine_loop.step_frame(wall_dt);

        if !report.paused {
            let spans = &mut self.span_scratch;
            spans.clear();

            let base_tick = self
                .engine_loop
                .stats()
                .tick_index
                .saturating_sub(u64::from(report.steps));
            for step_offset in 0..report.steps {
                let tick_start = Instant::now();
                let mut ctx = SubsystemContext::with_services(
                    base_tick + u64::from(step_offset) + 1,
                    report.frame_index,
                    &self.events,
                    &self.workers,
                    &self.memory,
                    &mut self.diagnostics,
                );
                let res = self.subsystems.fixed_update_all_timed(
                    &mut ctx,
                    report.fixed_dt,
                    |ctx, id, ms| {
                        if let Some(diag) = ctx.diagnostics.as_deref_mut() {
                            diag.record_subsystem_fixed_ms(id.as_str(), ms);
                        }
                        spans.push((id, ms));
                    },
                );
                if let Err(err) = res {
                    self.diagnostics
                        .record_error("fixed_update", err.to_string());
                    return Err(err);
                }
                let tick_ms = (tick_start.elapsed().as_secs_f32() * 1000.0).max(0.000_1);
                self.diagnostics.record_tick_ms(tick_ms);
            }

            let mut frame_ctx = SubsystemContext::with_services(
                self.engine_loop.stats().tick_index,
                report.frame_index,
                &self.events,
                &self.workers,
                &self.memory,
                &mut self.diagnostics,
            );
            let res = self.subsystems.frame_update_all_timed(
                &mut frame_ctx,
                report.alpha,
                |ctx, id, ms| {
                    if let Some(diag) = ctx.diagnostics.as_deref_mut() {
                        diag.record_subsystem_frame_ms(id.as_str(), ms);
                    }
                    spans.push((id, ms));
                },
            );
            if let Err(err) = res {
                self.diagnostics
                    .record_error("frame_update", err.to_string());
                return Err(err);
            }

            let frame_ms = (frame_start.elapsed().as_secs_f32() * 1000.0).max(0.000_1);
            self.diagnostics.record_frame_ms(frame_ms);
            self.diagnostics.maybe_record_slow("frame", frame_ms, || {
                spans
                    .iter()
                    .map(|&(id, wall_ms)| SlowSpan {
                        name: id.as_str().to_owned(),
                        wall_ms,
                        cpu_ms: None,
                        depth: 0,
                    })
                    .collect()
            });
        }

        Ok(report)
    }

    /// Performs an idempotent, deterministic shutdown of subsystems and worker threads.
    pub fn shutdown(&mut self) -> EngineResult<()> {
        if matches!(
            self.state(),
            EngineState::ShuttingDown | EngineState::Stopped
        ) {
            return Ok(());
        }
        self.engine_loop.stop();
        let stats = self.engine_loop.stats();
        let subsystems = &mut self.subsystems;
        let workers = &mut self.workers;
        let events = &self.events;
        let memory = &self.memory;
        let diagnostics = &mut self.diagnostics;
        let res = self.lifecycle.shutdown_with(|| {
            let sub_res = {
                let mut ctx = SubsystemContext::with_services(
                    stats.tick_index,
                    stats.frame_index,
                    events,
                    workers,
                    memory,
                    diagnostics,
                );
                subsystems.shutdown_all(&mut ctx)
            };
            workers.shutdown();
            sub_res
        });

        if let Some(ev) = self.lifecycle.history().back().cloned() {
            let _ = self.events.publish(ev);
        }
        match res {
            Ok(_) => Ok(()),
            Err(err) => {
                self.diagnostics.record_error("shutdown", err.to_string());
                Err(err)
            }
        }
    }

    /// Builds a full diagnostic snapshot including optional external [`ResourceStoreStats`].
    pub fn diagnostics_snapshot(&self) -> DiagnosticSnapshot {
        self.diagnostics_snapshot_with_resources(Vec::new())
    }

    /// Builds a full diagnostic snapshot with caller-supplied resource store statistics.
    pub fn diagnostics_snapshot_with_resources(
        &self,
        resources: Vec<ResourceStoreStats>,
    ) -> DiagnosticSnapshot {
        let history: Vec<_> = self.lifecycle.history().iter().cloned().collect();
        self.diagnostics.snapshot(DiagnosticInputs {
            engine_state: self.state(),
            frame_stats: self.engine_loop.stats(),
            event_bus: self.events.stats(),
            worker_pool: self.workers.stats(),
            memory: self.memory.report(),
            resources,
            lifecycle_history: &history,
        })
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        if !self.state().is_terminal() {
            let _ = self.shutdown();
        }
    }
}
