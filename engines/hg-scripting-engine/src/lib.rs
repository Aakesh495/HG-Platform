//! # `hg-scripting-engine` — HG Scripting Engine
//!
//! Safe (`#![forbid(unsafe_code)]`), `LGPL-3.0-or-later` deterministic scripting runtime for
//! HG Platform, providing:
//! - Independent versioned `hg_script_v1` guest-host ABI (decoupled from `hg_mod_v1`).
//! - Shared `wasmi::Engine` reuse from `hg-mod-engine` (zero duplicate WASM VM).
//! - Deny-by-default capability enforcement bounded by parent mod permissions.
//! - Explicit lifecycle (`Discovered → Validated → Prepared → Loaded → Active ⇄ Suspended → Unloading → Unloaded`).
//! - Bounded, deterministic priority scheduler with round-robin fairness and fuel/failure policies.
//! - Event bridge reusing `hg_mod_engine::ModEventDispatcher` (bounded queue, recursion guard, error isolation).
//! - Isolated per-script storage and versioned configuration with secret-key rejection and corruption recovery.
//! - Controlled hot reload with config preservation, pinned-resource protection, and rollback.
//! - Redacted `hg.script.*` diagnostics and [`ScriptingEngineSubsystem`] mounted into `hg-core`.
//!
//! ## Licensing Boundary
//! Licensed under `LGPL-3.0-or-later`. MIT-licensed launcher crates (`apps/hg-launcher`,
//! `crates/*`, `runtimes/hg-native-client`) must never depend on `hg-scripting-engine`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod api;
pub mod config;
pub mod diagnostics;
pub mod engine;
pub mod error;
pub mod events;
pub mod manifest;
pub mod permissions;
pub mod reload;
pub mod runtime;
pub mod scheduler;
pub mod script;
pub mod storage;

pub use api::{
    check_script_api_compatibility, compute_script_set_digest, encode_api_version_code, status,
    ScriptCompatibilityEntry, HG_SCRIPT_V1_IMPORTS, MAX_DEFERRED_PAYLOAD_BYTES,
    MAX_DEFERRED_REQUESTS_PER_CALL, MAX_DEFERRED_TAG_BYTES, MAX_KEY_BYTES, MAX_LOG_BYTES,
    MAX_RESOURCE_KEY_BYTES, MAX_STORAGE_VALUE_BYTES, SCRIPT_API_VERSION, SCRIPT_API_VERSION_CODE,
    SCRIPT_HOST_MODULE,
};
pub use config::{
    ScriptingEngineConfig, DEFAULT_COOLDOWN_TICKS, DEFAULT_EVENT_QUEUE_CAPACITY,
    DEFAULT_MAX_CONSECUTIVE_FAILURES, DEFAULT_MAX_EVENT_RECURSION, DEFAULT_MAX_FUEL_PER_TICK,
    DEFAULT_MAX_SCRIPTS, DEFAULT_MAX_SCRIPT_LOGS_PER_WINDOW, DEFAULT_MAX_SCRIPT_STORAGE_BYTES,
    DEFAULT_MAX_TASKS_PER_TICK, DEFAULT_MAX_WASM_MODULE_BYTES, DEFAULT_SCHEDULER_QUEUE_CAPACITY,
    DEFAULT_SCRIPTING_MEMORY_BUDGET_BYTES, DEFAULT_SCRIPT_FUEL_PER_CALL,
    DEFAULT_WASM_MAX_MEMORY_BYTES, DEFAULT_WASM_MAX_TABLE_ELEMENTS, HG_SCRIPT_HOST_ENGINE_VERSION,
    MAX_SCRIPT_FUEL_PER_CALL, MAX_WASM_MEMORY_BYTES, SCRIPT_MANIFEST_FORMAT_VERSION,
};
pub use diagnostics::{ScriptDiagnosticsSnapshot, ScriptStatusSnapshot};
pub use engine::{
    ScriptingEngine, ScriptingEngineSubsystem, TickStepReport, SCRIPTING_ENGINE_SUBSYSTEM_ID,
};
pub use error::{ScriptError, ScriptResult};
pub use events::{ScriptDispatchReport, ScriptEvent, ScriptEventBridge};
pub use manifest::{
    ScriptConfigSchema, ScriptDependency, ScriptExecutionLimits, ScriptManifest, ScriptMetadata,
    ScriptRuntimeKind, MAX_SCRIPT_DEPS, MAX_SCRIPT_DESCRIPTION_LEN, MAX_SCRIPT_EVENTS,
    MAX_SCRIPT_MANIFEST_BYTES, MAX_SCRIPT_META_STR_LEN, MAX_SCRIPT_RESOURCES,
};
pub use permissions::{ScriptCapability, ScriptPermissions};
pub use reload::{validate_script_reload, ScriptReloadReport};
#[cfg(feature = "wasm-runtime")]
pub use runtime::wasm::WasmScriptRuntime;
pub use runtime::{DeferredTaskRequest, ScriptContext, ScriptRuntime, ScriptRuntimeUsage};
pub use scheduler::{
    FailurePolicy, ScriptAccounting, ScriptScheduler, ScriptTask, ScriptTaskId, ScriptTaskKind,
};
pub use script::{
    ScriptId, ScriptIdentity, ScriptLifecycleEvent, ScriptLifecycleState, ScriptOwner,
    ScriptPriority, ScriptVersion, ScriptVersionReq,
};
pub use storage::{
    validate_secret_free_keys, validate_storage_key, ScriptConfigFile, ScriptConfigMigrator,
    ScriptStorage, MAX_SCRIPT_CONFIG_BYTES,
};
