//! # `hg-core` — HG Core Engine Foundation
//!
//! Reusable, safe (`#![forbid(unsafe_code)]`), `LGPL-3.0-or-later` core engine
//! infrastructure for the HG Platform.
//!
//! ## Phase 2 Modules
//! - [`config`] — Validated [`EngineConfig`] with documented bounds and defaults.
//! - [`error`] — Central [`EngineError`], [`ConfigError`], and [`EngineResult`] types.
//! - [`lifecycle`] — Deterministic [`EngineState`] transition matrix and [`EngineLifecycle`].
//! - [`subsystem`] — Deterministic [`SubsystemRegistry`] with dependency validation and reverse teardown.
//! - [`engine_loop`] — Allocation-free fixed-timestep [`FixedTimestepClock`] and [`EngineLoop`].
//! - [`events`] — Typed, bounded, pull-based publish/subscribe [`EventBus`].
//! - [`worker_pool`] — Bounded CPU [`WorkerPool`] with cancellation and panic isolation.
//! - [`resources`] — Generational [`ResourceStore`] with ref-tracking and validation hooks.
//! - [`memory`] — Atomic per-subsystem logical [`MemoryBudgetManager`] and RAII tokens.
//! - [`diagnostics`] — Unified [`EngineDiagnostics`] and serializable [`DiagnosticSnapshot`].
//! - [`engine`] — High-level [`Engine`] orchestrator and [`EngineBuilder`] façade.
//!
//! ## Licensing Boundary
//! This crate is licensed under `LGPL-3.0-or-later`. MIT-licensed launcher crates
//! (`apps/hg-launcher` and `crates/*`) must never depend on `hg-core`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod config;
pub mod diagnostics;
pub mod engine;
pub mod engine_loop;
pub mod error;
pub mod events;
pub mod lifecycle;
pub mod memory;
pub mod resources;
pub mod subsystem;
pub mod worker_pool;

pub use config::{
    EngineConfig, DEFAULT_ENGINE_NAME, DEFAULT_LIFECYCLE_HISTORY_CAPACITY, MAX_ENGINE_NAME_LEN,
    MAX_LIFECYCLE_HISTORY_CAPACITY, MIN_LIFECYCLE_HISTORY_CAPACITY,
};
pub use diagnostics::{
    DiagnosticInputs, DiagnosticSeverity, DiagnosticSnapshot, EngineDiagnostics, EngineHealth,
    ErrorRecord, RollingTiming, SubsystemTimingSnapshot, DEFAULT_ERROR_RING_CAPACITY,
    DEFAULT_SLOW_THRESHOLD_MS, DEFAULT_SNAPSHOT_SLOW_LIMIT, DEFAULT_TIMING_ROTATION_SAMPLES,
    MAX_SUBSYSTEM_TIMING_ENTRIES,
};
pub use engine::{Engine, EngineBuilder};
pub use engine_loop::{
    EngineLoop, FixedTimestepClock, FrameStats, FrameStepReport, LoopConfig, DEFAULT_FIXED_TICK_HZ,
    DEFAULT_MAX_FRAME_DT_MS, DEFAULT_MAX_STEPS_PER_FRAME, MAX_FIXED_TICK_HZ, MAX_MAX_FRAME_DT_MS,
    MAX_MAX_STEPS_PER_FRAME, MAX_TARGET_FRAME_HZ, MIN_FIXED_TICK_HZ, MIN_MAX_FRAME_DT_MS,
    MIN_MAX_STEPS_PER_FRAME, MIN_TARGET_FRAME_HZ,
};
pub use error::{ConfigError, EngineError, EngineResult};
pub use events::{
    EngineEvent, EventBus, EventBusStats, EventReader, OverflowPolicy, PublishReport,
    SubscriptionId, DEFAULT_EVENT_CHANNEL_CAPACITY,
};
pub use lifecycle::{EngineLifecycle, EngineState, LifecycleEvent};
pub use memory::{
    BudgetConfig, BudgetEvent, BudgetEventKind, MemoryBudgetManager, MemoryBudgetReport,
    OwnedBudgetToken, SubsystemBudgetLimit, SubsystemBudgetReport, DEFAULT_GLOBAL_HARD_LIMIT_BYTES,
    DEFAULT_GLOBAL_SOFT_RATIO,
};
pub use resources::{
    NoopBudget, ResourceBudget, ResourceId, ResourceMeta, ResourceState, ResourceStore,
    ResourceStoreStats, ResourceValidator,
};
pub use subsystem::{
    Subsystem, SubsystemContext, SubsystemDescriptor, SubsystemId, SubsystemRegistry,
};
pub use worker_pool::{
    CancelToken, ShutdownMode, TaskHandle, TaskOutcome, TaskPriority, WorkerPool, WorkerPoolConfig,
    WorkerPoolStats, DEFAULT_MAX_WORKERS, DEFAULT_QUEUE_CAPACITY, DEFAULT_RESERVED_THREADS,
    DEFAULT_THREAD_NAME_PREFIX, MAX_ALLOWED_WORKERS, MAX_QUEUE_CAPACITY,
};
