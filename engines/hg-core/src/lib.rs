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
//!
//! ## Licensing Boundary
//! This crate is licensed under `LGPL-3.0-or-later`. MIT-licensed launcher crates
//! (`apps/hg-launcher` and `crates/*`) must never depend on `hg-core`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod config;
pub mod error;
pub mod lifecycle;
pub mod subsystem;

pub use config::{
    EngineConfig, DEFAULT_ENGINE_NAME, DEFAULT_LIFECYCLE_HISTORY_CAPACITY, MAX_ENGINE_NAME_LEN,
    MAX_LIFECYCLE_HISTORY_CAPACITY, MIN_LIFECYCLE_HISTORY_CAPACITY,
};
pub use error::{ConfigError, EngineError, EngineResult};
pub use lifecycle::{EngineLifecycle, EngineState, LifecycleEvent};
pub use subsystem::{
    Subsystem, SubsystemContext, SubsystemDescriptor, SubsystemId, SubsystemRegistry,
};
