//! Validated configuration and conservative resource bounds for `hg-scripting-engine`.
//!
//! Defaults are tuned for modest Windows hardware (AMD Ryzen 7 5825U, 16 GB RAM).

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::api::SCRIPT_API_VERSION;
use crate::error::{ScriptError, ScriptResult};
use crate::permissions::ScriptCapability;
use crate::scheduler::FailurePolicy;

/// Current strict script manifest format version.
pub const SCRIPT_MANIFEST_FORMAT_VERSION: u32 = 1;
/// Advertised HG Engine version used for script compatibility checks.
pub const HG_SCRIPT_HOST_ENGINE_VERSION: &str = "0.11.0";

/// Default maximum simultaneously registered scripts.
pub const DEFAULT_MAX_SCRIPTS: usize = 64;
/// Default maximum raw `.wasm` binary size (`2 MiB`).
pub const DEFAULT_MAX_WASM_MODULE_BYTES: usize = 2 * 1024 * 1024;
/// Default per-script linear memory limit (`8 MiB`, logical ceiling).
pub const DEFAULT_WASM_MAX_MEMORY_BYTES: usize = 8 * 1024 * 1024;
/// Hard ceiling for per-script linear memory (`64 MiB`).
pub const MAX_WASM_MEMORY_BYTES: usize = 64 * 1024 * 1024;
/// Default per-script table element ceiling.
pub const DEFAULT_WASM_MAX_TABLE_ELEMENTS: usize = 1024;
/// Default fuel budget per individual script invocation.
pub const DEFAULT_SCRIPT_FUEL_PER_CALL: u64 = 500_000;
/// Hard ceiling for fuel budget per call (`50_000_000`).
pub const MAX_SCRIPT_FUEL_PER_CALL: u64 = 50_000_000;
/// Default maximum total fuel consumed across all scripts in one scheduler tick.
pub const DEFAULT_MAX_FUEL_PER_TICK: u64 = 5_000_000;
/// Default bounded scheduler task queue depth.
pub const DEFAULT_SCHEDULER_QUEUE_CAPACITY: usize = 256;
/// Default maximum scheduled tasks executed per tick.
pub const DEFAULT_MAX_TASKS_PER_TICK: usize = 32;
/// Default maximum consecutive script failures before applying [`FailurePolicy`].
pub const DEFAULT_MAX_CONSECUTIVE_FAILURES: u32 = 3;
/// Default cooldown ticks applied when [`FailurePolicy::Cooldown`] triggers.
pub const DEFAULT_COOLDOWN_TICKS: u64 = 20;
/// Default bounded event queue depth.
pub const DEFAULT_EVENT_QUEUE_CAPACITY: usize = 256;
/// Default maximum nested event dispatch recursion depth.
pub const DEFAULT_MAX_EVENT_RECURSION: usize = 4;
/// Default maximum sanitized log lines emitted per script per window.
pub const DEFAULT_MAX_SCRIPT_LOGS_PER_WINDOW: usize = 64;
/// Default per-script persistent storage quota (`512 KiB`).
pub const DEFAULT_MAX_SCRIPT_STORAGE_BYTES: u64 = 512 * 1024;
/// Default logical memory budget advertised to `hg-core::MemoryBudgetManager` (`16 MiB`).
pub const DEFAULT_SCRIPTING_MEMORY_BUDGET_BYTES: u64 = 16 * 1024 * 1024;

/// Central validated configuration for [`crate::ScriptingEngine`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptingEngineConfig {
    /// Optional isolated root directory for per-script private storage and config.
    pub storage_root: Option<PathBuf>,
    /// HG Engine version advertised for script compatibility checks.
    pub engine_version: String,
    /// HG Script API version advertised for `hg_script_v1` compatibility checks.
    pub script_api_version: String,
    /// Maximum registered scripts allowed simultaneously.
    pub max_scripts: usize,
    /// Maximum raw WASM module size in bytes.
    pub max_wasm_module_bytes: usize,
    /// Default linear memory ceiling per script instance (bytes).
    pub wasm_max_memory_bytes: usize,
    /// Default table element ceiling per script instance.
    pub wasm_max_table_elements: usize,
    /// Default fuel granted per single script invocation.
    pub default_fuel_per_call: u64,
    /// Global aggregate fuel ceiling across one scheduler tick.
    pub max_fuel_per_tick: u64,
    /// Bounded task queue depth in the script scheduler.
    pub scheduler_queue_capacity: usize,
    /// Maximum tasks drained and executed during a single scheduler tick.
    pub max_tasks_per_tick: usize,
    /// Consecutive failures before applying [`Self::failure_policy`].
    pub max_consecutive_failures: u32,
    /// Cooldown duration (ticks) when [`FailurePolicy::Cooldown`] is selected.
    pub cooldown_ticks: u64,
    /// Policy applied when a script exceeds budget or repeatedly traps.
    pub failure_policy: FailurePolicy,
    /// Bounded event queue depth for the script event bridge.
    pub event_queue_capacity: usize,
    /// Maximum recursive event dispatch depth.
    pub max_event_recursion: usize,
    /// Maximum sanitized log lines accepted per script per reset window.
    pub max_script_logs_per_window: usize,
    /// Maximum total persistent storage bytes allowed per script.
    pub max_script_storage_bytes: u64,
    /// Capabilities permitted by host policy (strictly deny-by-default otherwise).
    pub allowed_capabilities: BTreeSet<ScriptCapability>,
    /// Logical memory budget advertised to `hg-core::MemoryBudgetManager`.
    ///
    /// Note: this is a logical estimate, not an OS-enforced RSS limit.
    pub memory_budget_bytes: u64,
}

impl Default for ScriptingEngineConfig {
    fn default() -> Self {
        let mut allowed = BTreeSet::new();
        allowed.insert(ScriptCapability::ReadTick);
        allowed.insert(ScriptCapability::ReadIdentity);
        allowed.insert(ScriptCapability::Log);
        allowed.insert(ScriptCapability::ReadConfig);
        allowed.insert(ScriptCapability::ReadStorage);
        allowed.insert(ScriptCapability::WriteStorage);
        allowed.insert(ScriptCapability::SubscribeEvents);
        allowed.insert(ScriptCapability::LookupResource);
        allowed.insert(ScriptCapability::ScheduleDeferredTask);
        Self {
            storage_root: None,
            engine_version: HG_SCRIPT_HOST_ENGINE_VERSION.to_owned(),
            script_api_version: SCRIPT_API_VERSION.to_owned(),
            max_scripts: DEFAULT_MAX_SCRIPTS,
            max_wasm_module_bytes: DEFAULT_MAX_WASM_MODULE_BYTES,
            wasm_max_memory_bytes: DEFAULT_WASM_MAX_MEMORY_BYTES,
            wasm_max_table_elements: DEFAULT_WASM_MAX_TABLE_ELEMENTS,
            default_fuel_per_call: DEFAULT_SCRIPT_FUEL_PER_CALL,
            max_fuel_per_tick: DEFAULT_MAX_FUEL_PER_TICK,
            scheduler_queue_capacity: DEFAULT_SCHEDULER_QUEUE_CAPACITY,
            max_tasks_per_tick: DEFAULT_MAX_TASKS_PER_TICK,
            max_consecutive_failures: DEFAULT_MAX_CONSECUTIVE_FAILURES,
            cooldown_ticks: DEFAULT_COOLDOWN_TICKS,
            failure_policy: FailurePolicy::Suspend,
            event_queue_capacity: DEFAULT_EVENT_QUEUE_CAPACITY,
            max_event_recursion: DEFAULT_MAX_EVENT_RECURSION,
            max_script_logs_per_window: DEFAULT_MAX_SCRIPT_LOGS_PER_WINDOW,
            max_script_storage_bytes: DEFAULT_MAX_SCRIPT_STORAGE_BYTES,
            allowed_capabilities: allowed,
            memory_budget_bytes: DEFAULT_SCRIPTING_MEMORY_BUDGET_BYTES,
        }
    }
}

impl ScriptingEngineConfig {
    /// Validates all version strings and numeric bounds.
    pub fn validate(self) -> ScriptResult<Self> {
        semver::Version::parse(&self.engine_version).map_err(|e| ScriptError::InvalidConfig {
            field: "engine_version",
            message: e.to_string(),
        })?;
        semver::Version::parse(&self.script_api_version).map_err(|e| {
            ScriptError::InvalidConfig {
                field: "script_api_version",
                message: e.to_string(),
            }
        })?;
        if self.max_scripts == 0 || self.max_scripts > 1024 {
            return Err(ScriptError::InvalidConfig {
                field: "max_scripts",
                message: "must be within 1..=1024".to_owned(),
            });
        }
        if self.max_wasm_module_bytes < 64 || self.max_wasm_module_bytes > 32 * 1024 * 1024 {
            return Err(ScriptError::InvalidConfig {
                field: "max_wasm_module_bytes",
                message: "must be within 64..=33554432 bytes".to_owned(),
            });
        }
        if self.wasm_max_memory_bytes < 64 * 1024
            || self.wasm_max_memory_bytes > MAX_WASM_MEMORY_BYTES
        {
            return Err(ScriptError::InvalidConfig {
                field: "wasm_max_memory_bytes",
                message: format!("must be within 65536..={MAX_WASM_MEMORY_BYTES} bytes"),
            });
        }
        if self.wasm_max_table_elements == 0 || self.wasm_max_table_elements > 65_536 {
            return Err(ScriptError::InvalidConfig {
                field: "wasm_max_table_elements",
                message: "must be within 1..=65536".to_owned(),
            });
        }
        if self.default_fuel_per_call == 0 || self.default_fuel_per_call > MAX_SCRIPT_FUEL_PER_CALL
        {
            return Err(ScriptError::InvalidConfig {
                field: "default_fuel_per_call",
                message: format!("must be within 1..={MAX_SCRIPT_FUEL_PER_CALL}"),
            });
        }
        if self.max_fuel_per_tick < self.default_fuel_per_call {
            return Err(ScriptError::InvalidConfig {
                field: "max_fuel_per_tick",
                message: "must be >= default_fuel_per_call".to_owned(),
            });
        }
        if self.scheduler_queue_capacity == 0 || self.scheduler_queue_capacity > 65_536 {
            return Err(ScriptError::InvalidConfig {
                field: "scheduler_queue_capacity",
                message: "must be within 1..=65536".to_owned(),
            });
        }
        if self.max_tasks_per_tick == 0 || self.max_tasks_per_tick > self.scheduler_queue_capacity {
            return Err(ScriptError::InvalidConfig {
                field: "max_tasks_per_tick",
                message: "must be within 1..=scheduler_queue_capacity".to_owned(),
            });
        }
        if self.max_consecutive_failures == 0 || self.max_consecutive_failures > 100 {
            return Err(ScriptError::InvalidConfig {
                field: "max_consecutive_failures",
                message: "must be within 1..=100".to_owned(),
            });
        }
        if self.event_queue_capacity == 0 || self.event_queue_capacity > 65_536 {
            return Err(ScriptError::InvalidConfig {
                field: "event_queue_capacity",
                message: "must be within 1..=65536".to_owned(),
            });
        }
        if self.max_event_recursion == 0 || self.max_event_recursion > 32 {
            return Err(ScriptError::InvalidConfig {
                field: "max_event_recursion",
                message: "must be within 1..=32".to_owned(),
            });
        }
        if self.max_script_storage_bytes < 1024 {
            return Err(ScriptError::InvalidConfig {
                field: "max_script_storage_bytes",
                message: "must be >= 1024 bytes".to_owned(),
            });
        }
        if self.memory_budget_bytes == 0 {
            return Err(ScriptError::InvalidConfig {
                field: "memory_budget_bytes",
                message: "must be > 0".to_owned(),
            });
        }
        Ok(self)
    }
}
