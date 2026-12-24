//! Shared script runtime trait, execution context, and usage diagnostics.

#[cfg(feature = "wasm-runtime")]
pub mod wasm;

use std::collections::{BTreeMap, BTreeSet};

use crate::error::ScriptResult;
use crate::events::ScriptEvent;
use crate::manifest::ScriptRuntimeKind;
use crate::permissions::ScriptPermissions;
use crate::script::ScriptId;

/// Bounded deferred task request emitted by a script via `hg_script_defer_task`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeferredTaskRequest {
    /// Bounded task tag string.
    pub tag: String,
    /// Bounded UTF-8 payload string.
    pub payload: String,
}

/// Host-controlled execution context passed to a [`ScriptRuntime`].
///
/// Contains **zero** credentials, raw filesystem handles, database connections, or internal
/// mutable engine references.
#[derive(Debug, Clone)]
pub struct ScriptContext {
    /// Calling script identity.
    pub script_id: ScriptId,
    /// Immutable host-enforced capability set.
    pub permissions: ScriptPermissions,
    /// Current simulation tick index.
    pub current_tick: u64,
    /// Remaining sanitized log entries accepted in the current window.
    pub log_budget: usize,
    /// Per-script storage byte quota.
    pub storage_quota_bytes: u64,
    /// Read-only snapshot of approved configuration key-values serialized as JSON strings.
    pub config_snapshot: BTreeMap<String, String>,
    /// Script-owned isolated key-value storage stage (synced atomically by the host).
    pub storage_snapshot: BTreeMap<String, String>,
    /// Pre-approved logical resource keys visible to `hg_script_resource_exists`.
    pub approved_resources: BTreeSet<String>,
    /// Per-call fuel override clamped to host policy.
    pub fuel_per_call: u64,
    /// Per-script linear memory limit override clamped to host policy.
    pub max_memory_bytes: usize,
    /// Per-script table element limit override clamped to host policy.
    pub max_table_elements: usize,
}

impl ScriptContext {
    /// Creates a new isolated host context for `script_id`.
    pub fn new(
        script_id: ScriptId,
        permissions: ScriptPermissions,
        log_budget: usize,
        storage_quota_bytes: u64,
        fuel_per_call: u64,
        max_memory_bytes: usize,
        max_table_elements: usize,
    ) -> Self {
        Self {
            script_id,
            permissions,
            current_tick: 0,
            log_budget,
            storage_quota_bytes,
            config_snapshot: BTreeMap::new(),
            storage_snapshot: BTreeMap::new(),
            approved_resources: BTreeSet::new(),
            fuel_per_call,
            max_memory_bytes,
            max_table_elements,
        }
    }
}

/// Snapshot of runtime resource usage and security counters.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScriptRuntimeUsage {
    /// Logical linear-memory estimate in bytes (not OS-enforced RSS).
    pub logical_memory_bytes: u64,
    /// Cumulative fuel consumed.
    pub fuel_consumed: u64,
    /// Fuel spent during the most recent call.
    pub last_call_fuel: u64,
    /// Total isolated traps/errors.
    pub trap_count: u64,
    /// Total capability denials enforced at host boundary.
    pub capability_denials: u64,
    /// Total sanitized log lines emitted.
    pub log_count: u64,
}

/// Uniform lifecycle contract implemented by every HG Scripting Engine backend.
///
/// Designing execution behind this trait keeps future optional backends decoupled from the
/// scheduler, permissions, storage, event bridge, and hot-reload orchestrator.
pub trait ScriptRuntime: Send {
    /// Backend runtime kind.
    fn kind(&self) -> ScriptRuntimeKind;
    /// Compiles and validates script code (rejects unauthorized imports).
    fn prepare(&mut self, module_bytes: &[u8], ctx: &ScriptContext) -> ScriptResult<()>;
    /// Instantiates the isolated sandbox store without executing callbacks.
    fn load(&mut self, ctx: &mut ScriptContext) -> ScriptResult<()>;
    /// Runs optional initialization callback (`hg_script_init`).
    fn activate(&mut self, ctx: &mut ScriptContext) -> ScriptResult<()>;
    /// Runs optional tick callback (`hg_script_on_tick`).
    fn on_tick(&mut self, tick: u64, fuel_budget: u64, ctx: &mut ScriptContext)
        -> ScriptResult<()>;
    /// Delivers a typed event callback (`hg_script_on_event`).
    fn on_event(
        &mut self,
        event: &ScriptEvent,
        fuel_budget: u64,
        ctx: &mut ScriptContext,
    ) -> ScriptResult<()>;
    /// Delivers a deferred task callback (`hg_script_on_deferred`).
    fn on_deferred(
        &mut self,
        tag: &str,
        payload: &str,
        fuel_budget: u64,
        ctx: &mut ScriptContext,
    ) -> ScriptResult<()>;
    /// Calls an optional zero-arg exported `i32` function under fuel metering.
    fn call_export_i32(
        &mut self,
        name: &str,
        fuel_budget: u64,
        ctx: &mut ScriptContext,
    ) -> ScriptResult<i32>;
    /// Runs optional shutdown callback and drops all isolated guest memory.
    fn unload(&mut self, ctx: &mut ScriptContext) -> ScriptResult<()>;
    /// Current runtime resource usage snapshot.
    fn usage(&self) -> ScriptRuntimeUsage;
    /// Drains sanitized log entries emitted by the script since the last drain.
    fn drain_logs(&mut self) -> Vec<String>;
    /// Drains deferred task requests queued by the script during recent calls.
    fn drain_deferred_requests(&mut self) -> Vec<DeferredTaskRequest>;
    /// Returns the updated storage snapshot if the script mutated storage via `hg_script_storage_set`.
    fn take_dirty_storage(&mut self) -> Option<BTreeMap<String, String>>;
    /// Whether this runtime instance supports safe replacement during hot reload.
    fn supports_hot_reload(&self) -> bool;
}
