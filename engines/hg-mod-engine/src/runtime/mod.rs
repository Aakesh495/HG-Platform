//! Shared mod runtime interface and execution context.

pub mod declarative;
#[cfg(feature = "wasm-runtime")]
pub mod wasm;

use crate::error::ModResult;
use crate::events::ModEvent;
use crate::identity::ModId;
use crate::manifest::ModRuntimeKind;
use crate::package::ModPackage;
use crate::permissions::ModPermissions;

/// Host-controlled execution context supplied to a mod runtime.
///
/// Contains **zero** authentication secrets, credentials, raw filesystem handles, or unrestricted
/// engine internals.
#[derive(Debug, Clone)]
pub struct ModContext {
    /// Identity of the calling mod.
    pub mod_id: ModId,
    /// Host-enforced immutable capability set.
    pub permissions: ModPermissions,
    /// Advertised HG Engine version.
    pub engine_version: String,
    /// Advertised HG Mod API version.
    pub mod_api_version: String,
    /// Current simulation tick index.
    pub current_tick: u64,
    /// Remaining log messages accepted in the current diagnostic window.
    pub log_budget: usize,
}

impl ModContext {
    /// Creates a new isolated host context for `mod_id`.
    pub fn new(
        mod_id: ModId,
        permissions: ModPermissions,
        engine_version: String,
        mod_api_version: String,
        log_budget: usize,
    ) -> Self {
        Self {
            mod_id,
            permissions,
            engine_version,
            mod_api_version,
            current_tick: 0,
            log_budget,
        }
    }
}

/// Snapshot of runtime resource usage reported for diagnostics.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeUsageSnapshot {
    /// Estimated heap/linear-memory bytes held by this runtime instance.
    pub memory_bytes: u64,
    /// Cumulative fuel consumed (always `0` for declarative mods).
    pub fuel_consumed: u64,
    /// Most recent fuel consumed in a single invocation.
    pub last_call_fuel: u64,
    /// Total guest traps/failures isolated by this runtime.
    pub trap_count: u64,
    /// Total sanitized log lines emitted by this mod.
    pub log_count: u64,
}

/// Uniform lifecycle contract implemented by every HG Mod Engine execution backend.
pub trait ModRuntime: Send {
    /// Runtime category identifier.
    fn kind(&self) -> ModRuntimeKind;
    /// Prepares resources without activating callbacks (must be safe to roll back).
    fn prepare(&mut self, package: &ModPackage, ctx: &ModContext) -> ModResult<()>;
    /// Completes load and instantiates isolated execution state.
    fn load(&mut self, package: &ModPackage, ctx: &mut ModContext) -> ModResult<()>;
    /// Activates the mod and executes optional initialization entry point.
    fn activate(&mut self, ctx: &mut ModContext) -> ModResult<()>;
    /// Delivers a controlled typed host event (errors/traps must be isolated).
    fn on_event(&mut self, event: &ModEvent, ctx: &mut ModContext) -> ModResult<()>;
    /// Performs orderly shutdown and releases runtime memory.
    fn unload(&mut self, ctx: &mut ModContext) -> ModResult<()>;
    /// Returns current resource/fuel/trap diagnostics.
    fn usage(&self) -> RuntimeUsageSnapshot;
    /// Drains any buffered sanitized log lines emitted by this mod since last drain.
    fn drain_logs(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// Whether this runtime instance can safely be replaced during hot reload.
    fn supports_hot_reload(&self) -> bool {
        true
    }
}
