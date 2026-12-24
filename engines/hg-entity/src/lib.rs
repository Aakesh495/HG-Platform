//! # `hg-entity` — HG Entity Engine
//!
//! Safe (`#![forbid(unsafe_code)]`), deterministic, `LGPL-3.0-or-later` entity-component-system
//! foundation for the HG Platform native runtime.
//!
//! ## Architecture
//! - **Identity & lifecycle (`entity`):** World-scoped generational [`EntityId`] handles,
//!   explicit lifecycle states (`Created`, `Active`, `PendingDestroy`, `Destroyed`, `Recycled`),
//!   and bounded slot allocation with non-wrapping retirement at `u32::MAX`.
//! - **Component storage (`storage`):** Contiguous zero-`unsafe` [`SparseSet`] columns with
//!   `O(1)` insert/replace/swap-remove/lookup and memory accounting.
//! - **World & queries (`world`):** [`EntityWorld`] with runtime borrow-conflict detection
//!   (`RwLock::try_read`/`try_write`), zero-allocation closure queries (`for_each_one`,
//!   `for_each_two`, `for_each_two_mut`, `for_each_two_without`), and indexed smallest-set iteration.
//! - **System execution (`system`):** [`EntityScheduler`] with deterministic Kahn topological
//!   ordering, priority tie-breaking, enable/disable controls, reverse teardown, and per-system timings.
//! - **Integration (`integration`):** [`EntityEngineSubsystem`] mounting into `hg_core::Engine`,
//!   plus trait-based [`WorldContextHook`] and [`PhysicsBridge`] ports for future HG World and
//!   HG Physics engines (zero circular dependencies).
//! - **Diagnostics (`diagnostics`):** Serializable [`EntityDiagnosticsSnapshot`] with bounded
//!   entity/component/storage/query/system metrics.
//!
//! ## Licensing Boundary
//! Licensed under `LGPL-3.0-or-later`. MIT-licensed launcher crates (`apps/hg-launcher` and
//! `crates/*`) must never link against `hg-entity`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod diagnostics;
pub mod entity;
pub mod error;
pub mod integration;
pub mod storage;
pub mod system;
pub mod world;

pub use diagnostics::{EntityDiagnosticsSnapshot, EntitySystemTimingSnapshot};
pub use entity::{
    EntityAllocator, EntityId, EntityLifecycleEvent, EntityLifecycleState, EntityWorldId,
    DEFAULT_MAX_ENTITIES,
};
pub use error::{EntityError, EntityResult};
pub use integration::{
    EntityEngineSubsystem, EntityTransform, EntityVelocity, PhysicsBridge, WorldContextHook,
    ENTITY_ENGINE_SUBSYSTEM_ID,
};
pub use storage::{AnyComponentStorage, SparseSet};
pub use system::{EntityScheduler, EntitySystem, EntitySystemConfig, EntitySystemId, SystemAccess};
pub use world::EntityWorld;
