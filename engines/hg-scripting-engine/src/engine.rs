//! Central [`ScriptingEngine`] orchestrator and `hg-core::Subsystem` integration.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
#[cfg(feature = "wasm-runtime")]
use std::sync::Arc;
use std::time::{Duration, Instant};

use hg_core::{EngineResult, Subsystem, SubsystemContext, SubsystemDescriptor, SubsystemId};
use hg_mod_engine::{sha256_hex, EventDisposition, ModEngine, ModId, ModState};
use hg_performance::Gauge;

use crate::api::ScriptCompatibilityEntry;
use crate::config::ScriptingEngineConfig;
use crate::diagnostics::{ScriptDiagnosticsSnapshot, ScriptStatusSnapshot};
use crate::error::{ScriptError, ScriptResult};
use crate::events::{ScriptDispatchReport, ScriptEvent, ScriptEventBridge};
use crate::manifest::ScriptManifest;
use crate::permissions::{ScriptCapability, ScriptPermissions};
use crate::reload::{validate_script_reload, ScriptReloadReport};
#[cfg(feature = "wasm-runtime")]
use crate::runtime::wasm::WasmScriptRuntime;
use crate::runtime::{ScriptContext, ScriptRuntime};
use crate::scheduler::{FailurePolicy, ScriptScheduler, ScriptTaskId, ScriptTaskKind};
use crate::script::{
    ScriptId, ScriptLifecycleEvent, ScriptLifecycleState, ScriptOwner, ScriptPriority,
};
use crate::storage::{ScriptConfigFile, ScriptConfigMigrator, ScriptStorage};

/// Stable [`SubsystemId`] used when mounting [`ScriptingEngineSubsystem`] into `hg-core::Engine`.
pub const SCRIPTING_ENGINE_SUBSYSTEM_ID: SubsystemId = SubsystemId::new("hg_scripting_engine");
/// Bounded ring capacity for lifecycle history in diagnostics.
pub const MAX_LIFECYCLE_HISTORY: usize = 128;

struct ManagedScript {
    manifest: ScriptManifest,
    owner: ScriptOwner,
    module_bytes: Vec<u8>,
    module_digest: String,
    state: ScriptLifecycleState,
    permissions: ScriptPermissions,
    context: ScriptContext,
    runtime: Option<Box<dyn ScriptRuntime>>,
    config_file: Option<ScriptConfigFile>,
    last_error: Option<String>,
}

/// Core HG Scripting Engine orchestrating sandboxed WASM execution, scheduling, events,
/// isolated storage, hot reload, Mod Engine ownership binding, and redacted diagnostics.
pub struct ScriptingEngine {
    config: ScriptingEngineConfig,
    storage: Option<ScriptStorage>,
    scripts: BTreeMap<ScriptId, ManagedScript>,
    scheduler: ScriptScheduler,
    events: ScriptEventBridge,
    lifecycle_history: VecDeque<ScriptLifecycleEvent>,
    reload_success_count: u64,
    reload_failure_count: u64,
    current_tick: u64,
    #[cfg(feature = "wasm-runtime")]
    wasm_engine: Arc<wasmi::Engine>,
}

impl ScriptingEngine {
    /// Creates a new [`ScriptingEngine`] with its own fuel-metered `wasmi::Engine`.
    pub fn new(config: ScriptingEngineConfig) -> ScriptResult<Self> {
        let cfg = config.validate()?;
        #[cfg(feature = "wasm-runtime")]
        let wasm_engine = Arc::new(hg_mod_engine::create_shared_wasm_engine().map_err(|e| {
            ScriptError::Runtime {
                script_id: ScriptId::parse("engine_init").unwrap_or_else(|_| unreachable!()),
                message: format!("failed creating shared wasmi engine: {e}"),
            }
        })?);
        Self::build_inner(
            cfg,
            #[cfg(feature = "wasm-runtime")]
            wasm_engine,
        )
    }

    /// Creates a new [`ScriptingEngine`] **sharing** the exact [`wasmi::Engine`] owned by
    /// `mod_engine` so HG Platform runs a single WebAssembly engine instance.
    #[cfg(feature = "wasm-runtime")]
    pub fn with_shared_mod_wasm_engine(
        config: ScriptingEngineConfig,
        mod_engine: &ModEngine,
    ) -> ScriptResult<Self> {
        let cfg = config.validate()?;
        Self::build_inner(cfg, mod_engine.shared_wasm_engine())
    }

    fn build_inner(
        cfg: ScriptingEngineConfig,
        #[cfg(feature = "wasm-runtime")] wasm_engine: Arc<wasmi::Engine>,
    ) -> ScriptResult<Self> {
        let storage = if let Some(ref root) = cfg.storage_root {
            Some(ScriptStorage::new(root, cfg.max_script_storage_bytes)?)
        } else {
            None
        };
        let scheduler = ScriptScheduler::new(
            cfg.scheduler_queue_capacity,
            cfg.max_tasks_per_tick,
            cfg.max_fuel_per_tick,
            cfg.max_consecutive_failures,
            cfg.cooldown_ticks,
            cfg.failure_policy,
        );
        let events = ScriptEventBridge::new(cfg.event_queue_capacity, cfg.max_event_recursion);
        Ok(Self {
            config: cfg,
            storage,
            scripts: BTreeMap::new(),
            scheduler,
            events,
            lifecycle_history: VecDeque::with_capacity(MAX_LIFECYCLE_HISTORY),
            reload_success_count: 0,
            reload_failure_count: 0,
            current_tick: 0,
            #[cfg(feature = "wasm-runtime")]
            wasm_engine,
        })
    }

    /// Active validated configuration.
    pub const fn config(&self) -> &ScriptingEngineConfig {
        &self.config
    }

    /// Isolated per-script storage manager, if configured.
    pub const fn storage(&self) -> Option<&ScriptStorage> {
        self.storage.as_ref()
    }

    /// Current lifecycle state of `script_id`, if registered.
    pub fn state_of(&self, script_id: &ScriptId) -> Option<ScriptLifecycleState> {
        self.scripts.get(script_id).map(|s| s.state)
    }

    /// Returns all script IDs owned by `mod_id` in deterministic sorted order.
    pub fn scripts_owned_by_mod(&self, mod_id: &ModId) -> Vec<ScriptId> {
        self.scripts
            .iter()
            .filter_map(|(id, s)| match &s.owner {
                ScriptOwner::Mod { mod_id: owner } if owner == mod_id => Some(id.clone()),
                _ => None,
            })
            .collect()
    }

    /// Registers a standalone validated script in [`ScriptLifecycleState::Validated`].
    pub fn register_script(
        &mut self,
        manifest: ScriptManifest,
        module_bytes: Vec<u8>,
    ) -> ScriptResult<ScriptId> {
        manifest.validate()?;
        self.check_module_bytes(&manifest.id, &module_bytes)?;
        let permissions = ScriptPermissions::from_request(
            &manifest.id,
            &manifest.permissions,
            &self.config.allowed_capabilities,
        )?;
        self.register_inner(manifest, ScriptOwner::Standalone, module_bytes, permissions)
    }

    /// Registers a mod-owned script whose permissions are strictly bounded by the parent mod's
    /// granted [`hg_mod_engine::ModPermissions`] inside `mod_engine`.
    pub fn register_mod_script(
        &mut self,
        mod_engine: &ModEngine,
        mod_id: &ModId,
        manifest: ScriptManifest,
        module_bytes: Vec<u8>,
    ) -> ScriptResult<ScriptId> {
        manifest.validate()?;
        let mod_state = mod_engine
            .state_of(mod_id)
            .ok_or_else(|| ScriptError::ParentModError {
                script_id: manifest.id.clone(),
                mod_id: mod_id.as_str().to_owned(),
                reason: "parent mod is not registered".to_owned(),
            })?;
        if !matches!(
            mod_state,
            ModState::Resolved | ModState::Prepared | ModState::Loaded | ModState::Active
        ) {
            return Err(ScriptError::ParentModError {
                script_id: manifest.id.clone(),
                mod_id: mod_id.as_str().to_owned(),
                reason: format!("parent mod is not in a loadable state ({mod_state:?})"),
            });
        }
        let parent_perms =
            mod_engine
                .permissions_of(mod_id)
                .ok_or_else(|| ScriptError::ParentModError {
                    script_id: manifest.id.clone(),
                    mod_id: mod_id.as_str().to_owned(),
                    reason: "parent mod permissions unavailable".to_owned(),
                })?;
        self.check_module_bytes(&manifest.id, &module_bytes)?;
        let permissions = ScriptPermissions::from_parent_mod(
            &manifest.id,
            &manifest.permissions,
            parent_perms,
            &self.config.allowed_capabilities,
        )?;
        self.register_inner(
            manifest,
            ScriptOwner::Mod {
                mod_id: mod_id.clone(),
            },
            module_bytes,
            permissions,
        )
    }

    fn check_module_bytes(&self, script_id: &ScriptId, bytes: &[u8]) -> ScriptResult<()> {
        if bytes.is_empty() {
            return Err(ScriptError::Runtime {
                script_id: script_id.clone(),
                message: "script module bytes must not be empty".to_owned(),
            });
        }
        if bytes.len() > self.config.max_wasm_module_bytes {
            return Err(ScriptError::Runtime {
                script_id: script_id.clone(),
                message: format!(
                    "script module size {} exceeds limit {}",
                    bytes.len(),
                    self.config.max_wasm_module_bytes
                ),
            });
        }
        Ok(())
    }

    fn register_inner(
        &mut self,
        manifest: ScriptManifest,
        owner: ScriptOwner,
        module_bytes: Vec<u8>,
        permissions: ScriptPermissions,
    ) -> ScriptResult<ScriptId> {
        let id = manifest.id.clone();
        if self.scripts.contains_key(&id) {
            return Err(ScriptError::DuplicateScript(id));
        }
        if self.scripts.len() >= self.config.max_scripts {
            return Err(ScriptError::CapacityExceeded {
                kind: "scripts",
                limit: self.config.max_scripts,
            });
        }
        manifest.check_host_compatibility(
            &self.config.engine_version,
            &self.config.script_api_version,
        )?;

        if !manifest.event_subscriptions.is_empty() {
            permissions.require(&id, ScriptCapability::SubscribeEvents)?;
        }

        let fuel_per_call = manifest
            .execution_limits
            .max_fuel_per_call
            .map(|v| v.min(self.config.default_fuel_per_call))
            .unwrap_or(self.config.default_fuel_per_call);
        let max_memory_bytes = manifest
            .execution_limits
            .max_memory_bytes
            .map(|v| v.min(self.config.wasm_max_memory_bytes))
            .unwrap_or(self.config.wasm_max_memory_bytes);
        let max_table_elements = manifest
            .execution_limits
            .max_table_elements
            .map(|v| v.min(self.config.wasm_max_table_elements))
            .unwrap_or(self.config.wasm_max_table_elements);

        let mut context = ScriptContext::new(
            id.clone(),
            permissions.clone(),
            self.config.max_script_logs_per_window,
            self.config.max_script_storage_bytes,
            fuel_per_call,
            max_memory_bytes,
            max_table_elements,
        );
        context.approved_resources = manifest.resource_dependencies.clone();

        let digest = sha256_hex(&module_bytes);
        self.record_transition(
            &id,
            ScriptLifecycleState::Discovered,
            ScriptLifecycleState::Validated,
            None,
        );
        self.scripts.insert(
            id.clone(),
            ManagedScript {
                manifest,
                owner,
                module_bytes,
                module_digest: digest,
                state: ScriptLifecycleState::Validated,
                permissions,
                context,
                runtime: None,
                config_file: None,
                last_error: None,
            },
        );
        Ok(id)
    }

    /// Runs `Validated → Prepared` (compiles WASM, validates imports, initializes config/storage).
    pub fn prepare_script(
        &mut self,
        script_id: &ScriptId,
        migrator: Option<&ScriptConfigMigrator>,
    ) -> ScriptResult<()> {
        let (state, module_bytes, mut context, schema, hot_reloadable) = {
            let entry = self
                .scripts
                .get(script_id)
                .ok_or_else(|| ScriptError::ScriptNotFound(script_id.clone()))?;
            (
                entry.state,
                entry.module_bytes.clone(),
                entry.context.clone(),
                entry.manifest.config_schema.clone(),
                entry.manifest.hot_reloadable,
            )
        };
        if state != ScriptLifecycleState::Validated {
            return Err(ScriptError::InvalidTransition {
                script_id: script_id.clone(),
                from: state,
                to: ScriptLifecycleState::Prepared,
            });
        }

        let mut config_file = None;
        if let (Some(storage), Some(ref schema)) = (&self.storage, &schema) {
            match storage.load_or_init_config(script_id, schema, migrator) {
                Ok((cfg, _recovered)) => {
                    context.config_snapshot = cfg
                        .values
                        .iter()
                        .map(|(k, v)| (k.clone(), json_value_to_string(v)))
                        .collect();
                    config_file = Some(cfg);
                }
                Err(err) => {
                    self.mark_failed(script_id, &err);
                    return Err(err);
                }
            }
        } else if let Some(ref schema) = schema {
            context.config_snapshot = schema
                .defaults
                .iter()
                .map(|(k, v)| (k.clone(), json_value_to_string(v)))
                .collect();
            config_file = Some(ScriptConfigFile {
                schema_version: schema.schema_version,
                values: schema.defaults.clone(),
            });
        }

        if let Some(storage) = &self.storage {
            match storage.load_kv(script_id) {
                Ok((map, _recovered)) => {
                    context.storage_snapshot = map;
                }
                Err(err) => {
                    self.mark_failed(script_id, &err);
                    return Err(err);
                }
            }
        }

        let mut runtime = match self.create_runtime(hot_reloadable) {
            Ok(rt) => rt,
            Err(err) => {
                self.mark_failed(script_id, &err);
                return Err(err);
            }
        };
        if let Err(err) = runtime.prepare(&module_bytes, &context) {
            self.mark_failed(script_id, &err);
            return Err(err);
        }

        if let Some(entry) = self.scripts.get_mut(script_id) {
            entry.runtime = Some(runtime);
            entry.context = context;
            entry.config_file = config_file;
            entry.last_error = None;
        }
        self.set_state(script_id, ScriptLifecycleState::Prepared, None)
    }

    /// Runs `Prepared → Loaded` (instantiates isolated WASM store without activating callbacks).
    pub fn load_script(&mut self, script_id: &ScriptId) -> ScriptResult<()> {
        let entry = self
            .scripts
            .get_mut(script_id)
            .ok_or_else(|| ScriptError::ScriptNotFound(script_id.clone()))?;
        if entry.state != ScriptLifecycleState::Prepared {
            return Err(ScriptError::InvalidTransition {
                script_id: script_id.clone(),
                from: entry.state,
                to: ScriptLifecycleState::Loaded,
            });
        }
        entry.context.current_tick = self.current_tick;
        let load_res = match entry.runtime.as_mut() {
            Some(rt) => rt.load(&mut entry.context),
            None => Err(ScriptError::Runtime {
                script_id: script_id.clone(),
                message: "script runtime missing after prepare".to_owned(),
            }),
        };
        if let Err(err) = load_res {
            if let Some(mut rt) = entry.runtime.take() {
                let _ = rt.unload(&mut entry.context);
            }
            self.mark_failed(script_id, &err);
            return Err(err);
        }
        self.set_state(script_id, ScriptLifecycleState::Loaded, None)
    }

    /// Runs `Loaded → Active`, invokes `hg_script_init`, and attaches declared event subscriptions.
    pub fn activate_script(&mut self, script_id: &ScriptId) -> ScriptResult<()> {
        let (state, topics) = {
            let entry = self
                .scripts
                .get(script_id)
                .ok_or_else(|| ScriptError::ScriptNotFound(script_id.clone()))?;
            (entry.state, entry.manifest.event_subscriptions.clone())
        };
        if state != ScriptLifecycleState::Loaded {
            return Err(ScriptError::InvalidTransition {
                script_id: script_id.clone(),
                from: state,
                to: ScriptLifecycleState::Active,
            });
        }

        let act_res = {
            let entry = self
                .scripts
                .get_mut(script_id)
                .ok_or_else(|| ScriptError::ScriptNotFound(script_id.clone()))?;
            entry.context.current_tick = self.current_tick;
            match entry.runtime.as_mut() {
                Some(rt) => rt.activate(&mut entry.context),
                None => Err(ScriptError::Runtime {
                    script_id: script_id.clone(),
                    message: "script runtime missing during activate".to_owned(),
                }),
            }
        };
        if let Err(err) = act_res {
            if let Some(entry) = self.scripts.get_mut(script_id) {
                if let Some(mut rt) = entry.runtime.take() {
                    let _ = rt.unload(&mut entry.context);
                }
            }
            self.mark_failed(script_id, &err);
            return Err(err);
        }
        self.flush_script_storage(script_id)?;
        self.ingest_deferred_requests(script_id);

        for topic in topics {
            self.events.subscribe(script_id.clone(), topic, 0, false);
        }
        self.set_state(script_id, ScriptLifecycleState::Active, None)
    }

    /// Convenience helper advancing `Validated → Prepared → Loaded → Active` with rollback.
    pub fn start_script(&mut self, script_id: &ScriptId) -> ScriptResult<()> {
        self.prepare_script(script_id, None)?;
        self.load_script(script_id)?;
        self.activate_script(script_id)
    }

    /// Suspends an active script (`Active → Suspended`) and cancels pending tasks.
    pub fn suspend_script(
        &mut self,
        script_id: &ScriptId,
        reason: Option<String>,
    ) -> ScriptResult<()> {
        self.set_state(script_id, ScriptLifecycleState::Suspended, reason)?;
        self.scheduler.cancel_script_tasks(script_id);
        Ok(())
    }

    /// Resumes a suspended script (`Suspended → Active`) and resets failure streak/cooldown.
    pub fn resume_script(&mut self, script_id: &ScriptId) -> ScriptResult<()> {
        self.set_state(script_id, ScriptLifecycleState::Active, None)?;
        self.scheduler.reset_script_health(script_id);
        Ok(())
    }

    /// Unloads a script cleanly (`Unloading → Unloaded`), flushing storage and removing tasks
    /// and event subscriptions. Idempotent when already `Unloaded`.
    pub fn unload_script(&mut self, script_id: &ScriptId) -> ScriptResult<()> {
        let state = self
            .scripts
            .get(script_id)
            .ok_or_else(|| ScriptError::ScriptNotFound(script_id.clone()))?
            .state;
        if state == ScriptLifecycleState::Unloaded {
            return Ok(());
        }
        if state.can_transition_to(ScriptLifecycleState::Unloading) {
            let _ = self.set_state(script_id, ScriptLifecycleState::Unloading, None);
        }
        self.scheduler.cancel_script_tasks(script_id);
        self.events.remove_script(script_id);
        let _ = self.flush_script_storage(script_id);
        if let Some(entry) = self.scripts.get_mut(script_id) {
            if let Some(mut rt) = entry.runtime.take() {
                let _ = rt.unload(&mut entry.context);
            }
        }
        let _ = self.set_state(script_id, ScriptLifecycleState::Unloaded, None);
        Ok(())
    }

    /// Unloads all scripts owned by `mod_id` cleanly (called when parent mod unloads).
    pub fn unload_mod_scripts(&mut self, mod_id: &ModId) -> usize {
        let ids = self.scripts_owned_by_mod(mod_id);
        let count = ids.len();
        for id in ids {
            let _ = self.unload_script(&id);
        }
        count
    }

    /// Unloads, deregisters, and removes isolated storage for all scripts owned by `mod_id`.
    pub fn remove_mod_scripts_and_storage(&mut self, mod_id: &ModId) -> usize {
        let ids = self.scripts_owned_by_mod(mod_id);
        let count = ids.len();
        for id in ids {
            let _ = self.unload_script(&id);
            self.scheduler.remove_script(&id);
            self.events.remove_script(&id);
            if let Some(ref storage) = self.storage {
                let _ = storage.remove_script_storage(&id);
            }
            self.scripts.remove(&id);
        }
        count
    }

    /// Unloads every managed script cleanly in deterministic order.
    pub fn shutdown_all(&mut self) {
        let ids: Vec<ScriptId> = self.scripts.keys().cloned().collect();
        for id in ids {
            let _ = self.unload_script(&id);
        }
    }

    /// Enqueues a bounded task on the cooperative scheduler.
    pub fn enqueue_task(
        &mut self,
        script_id: &ScriptId,
        kind: ScriptTaskKind,
        priority_override: Option<ScriptPriority>,
        fuel_override: Option<u64>,
    ) -> ScriptResult<ScriptTaskId> {
        let entry = self
            .scripts
            .get(script_id)
            .ok_or_else(|| ScriptError::ScriptNotFound(script_id.clone()))?;
        if entry.state != ScriptLifecycleState::Active {
            return Err(ScriptError::InvalidTransition {
                script_id: script_id.clone(),
                from: entry.state,
                to: ScriptLifecycleState::Active,
            });
        }
        let prio = priority_override.unwrap_or(entry.manifest.execution_limits.priority);
        let fuel = fuel_override
            .map(|v| v.min(entry.context.fuel_per_call))
            .unwrap_or(entry.context.fuel_per_call);
        self.scheduler.enqueue(script_id.clone(), prio, kind, fuel)
    }

    /// Cancels a queued task by handle.
    pub fn cancel_task(&mut self, id: ScriptTaskId) -> bool {
        self.scheduler.cancel_task(id)
    }

    /// Enqueues tick tasks for all active scripts and executes up to `max_tasks_per_tick`
    /// tasks while respecting the aggregate `max_fuel_per_tick` budget.
    pub fn step_tick(&mut self, tick: u64) -> TickStepReport {
        self.current_tick = tick;
        let active_ids: Vec<(ScriptId, ScriptPriority, u64)> = self
            .scripts
            .iter()
            .filter(|(id, s)| {
                s.state == ScriptLifecycleState::Active && !self.scheduler.is_in_cooldown(id, tick)
            })
            .map(|(id, s)| {
                (
                    id.clone(),
                    s.manifest.execution_limits.priority,
                    s.context.fuel_per_call,
                )
            })
            .collect();

        let mut report = TickStepReport::default();
        for (id, prio, fuel) in active_ids {
            if self
                .scheduler
                .enqueue(id, prio, ScriptTaskKind::Tick(tick), fuel)
                .is_err()
            {
                report.queue_dropped += 1;
            }
        }

        let max_tasks = self.scheduler.max_tasks_per_tick();
        let mut remaining_fuel = self.scheduler.max_fuel_per_tick();

        for _ in 0..max_tasks {
            if remaining_fuel == 0 {
                break;
            }
            let Some(task) = self.scheduler.pop_next() else {
                break;
            };
            if self.scheduler.is_in_cooldown(&task.script_id, tick) {
                continue;
            }
            let task_budget = task.fuel_budget.min(remaining_fuel);
            let Some(entry) = self.scripts.get_mut(&task.script_id) else {
                continue;
            };
            if entry.state != ScriptLifecycleState::Active {
                continue;
            }
            entry.context.current_tick = tick;
            let prev_fuel = entry
                .runtime
                .as_ref()
                .map(|r| r.usage().fuel_consumed)
                .unwrap_or(0);
            let start = Instant::now();
            let exec_res = match entry.runtime.as_mut() {
                Some(rt) => match &task.kind {
                    ScriptTaskKind::Tick(t) => rt.on_tick(*t, task_budget, &mut entry.context),
                    ScriptTaskKind::Event(ev) => rt.on_event(ev, task_budget, &mut entry.context),
                    ScriptTaskKind::Deferred { tag, payload } => {
                        rt.on_deferred(tag, payload, task_budget, &mut entry.context)
                    }
                    ScriptTaskKind::ExportCall(name) => rt
                        .call_export_i32(name, task_budget, &mut entry.context)
                        .map(|_| ()),
                },
                None => Err(ScriptError::Runtime {
                    script_id: task.script_id.clone(),
                    message: "runtime missing during tick".to_owned(),
                }),
            };
            let elapsed_us = start.elapsed().as_micros() as u64;
            let new_fuel = entry
                .runtime
                .as_ref()
                .map(|r| r.usage().fuel_consumed)
                .unwrap_or(prev_fuel);
            let spent = new_fuel.saturating_sub(prev_fuel);
            remaining_fuel = remaining_fuel.saturating_sub(spent);
            report.total_fuel_spent = report.total_fuel_spent.saturating_add(spent);
            report.tasks_run += 1;

            match exec_res {
                Ok(()) => {
                    self.scheduler
                        .record_success(&task.script_id, spent, elapsed_us);
                    let _ = self.flush_script_storage(&task.script_id);
                    self.ingest_deferred_requests(&task.script_id);
                }
                Err(err) => {
                    let out_of_fuel = matches!(err, ScriptError::OutOfFuel { .. });
                    let msg = err.to_string();
                    if let Some(e) = self.scripts.get_mut(&task.script_id) {
                        e.last_error = Some(msg.clone());
                    }
                    report.errors.push((task.script_id.clone(), msg.clone()));
                    if let Some(policy) = self.scheduler.record_failure(
                        &task.script_id,
                        tick,
                        spent,
                        elapsed_us,
                        out_of_fuel,
                    ) {
                        self.apply_failure_policy(&task.script_id, policy, &msg);
                    }
                }
            }
        }
        report
    }

    /// Dispatches a typed [`ScriptEvent`] across subscribed active scripts with error isolation.
    pub fn dispatch_event(&mut self, event: &ScriptEvent) -> ScriptResult<ScriptDispatchReport> {
        let tick = self.current_tick;
        let scripts_ptr = &mut self.scripts;
        let report = self
            .events
            .dispatch_immediate(event, |script_id, _can_cancel, ev| {
                let Some(entry) = scripts_ptr.get_mut(script_id) else {
                    return Ok(EventDisposition::Continue);
                };
                if entry.state != ScriptLifecycleState::Active {
                    return Ok(EventDisposition::Continue);
                }
                entry.context.current_tick = tick;
                let budget = entry.context.fuel_per_call;
                let Some(rt) = entry.runtime.as_mut() else {
                    return Ok(EventDisposition::Continue);
                };
                match rt.on_event(ev, budget, &mut entry.context) {
                    Ok(()) => Ok(EventDisposition::Continue),
                    Err(err) => {
                        entry.last_error = Some(err.to_string());
                        Err(err)
                    }
                }
            })?;
        // Flush storage & deferred tasks for affected scripts cleanly outside the borrow.
        let ids: Vec<ScriptId> = self.scripts.keys().cloned().collect();
        for id in ids {
            let _ = self.flush_script_storage(&id);
            self.ingest_deferred_requests(&id);
        }
        Ok(report)
    }

    /// Enqueues an event onto the bounded event queue.
    pub fn enqueue_event(&mut self, event: &ScriptEvent) -> ScriptResult<()> {
        self.events.enqueue(event)
    }

    /// Drains up to `max_events` queued events and dispatches them deterministically.
    pub fn drain_events(&mut self, max_events: usize) -> Vec<ScriptDispatchReport> {
        let mut out = Vec::new();
        for _ in 0..max_events {
            let Some(ev) = self.events.pop_next() else {
                break;
            };
            match self.dispatch_event(&ev) {
                Ok(r) => out.push(r),
                Err(e) => {
                    tracing::warn!(target: "hg_scripting_engine", error = %e, "Queued script event dispatch halted");
                    break;
                }
            }
        }
        out
    }

    /// Invokes an optional exported zero-arg `i32` function on an active script.
    pub fn call_export_i32(&mut self, script_id: &ScriptId, name: &str) -> ScriptResult<i32> {
        let entry = self
            .scripts
            .get_mut(script_id)
            .ok_or_else(|| ScriptError::ScriptNotFound(script_id.clone()))?;
        if entry.state != ScriptLifecycleState::Active {
            return Err(ScriptError::InvalidTransition {
                script_id: script_id.clone(),
                from: entry.state,
                to: ScriptLifecycleState::Active,
            });
        }
        entry.context.current_tick = self.current_tick;
        let budget = entry.context.fuel_per_call;
        let Some(rt) = entry.runtime.as_mut() else {
            return Err(ScriptError::Runtime {
                script_id: script_id.clone(),
                message: "runtime missing".to_owned(),
            });
        };
        let res = rt.call_export_i32(name, budget, &mut entry.context);
        let _ = self.flush_script_storage(script_id);
        self.ingest_deferred_requests(script_id);
        res
    }

    /// Drains sanitized host logs emitted by `script_id`.
    pub fn drain_logs(&mut self, script_id: &ScriptId) -> Vec<String> {
        self.scripts
            .get_mut(script_id)
            .and_then(|e| e.runtime.as_mut())
            .map(|rt| rt.drain_logs())
            .unwrap_or_default()
    }

    /// Controlled hot reload: validates, prepares, loads, and activates replacement before
    /// replacing the active instance, preserving config and rolling back cleanly on failure.
    pub fn hot_reload(
        &mut self,
        replacement_manifest: ScriptManifest,
        replacement_bytes: Vec<u8>,
        pinned_resources: &BTreeSet<String>,
    ) -> ScriptResult<ScriptReloadReport> {
        let script_id = replacement_manifest.id.clone();
        if let Err(err) = replacement_manifest.validate() {
            self.reload_failure_count = self.reload_failure_count.saturating_add(1);
            return Err(err);
        }
        let (old_state, old_manifest, old_owner, old_config, old_storage_snap) = {
            let entry = self
                .scripts
                .get(&script_id)
                .ok_or_else(|| ScriptError::ScriptNotFound(script_id.clone()))?;
            (
                entry.state,
                entry.manifest.clone(),
                entry.owner.clone(),
                entry.config_file.clone(),
                entry.context.storage_snapshot.clone(),
            )
        };
        if let Err(err) = validate_script_reload(
            old_state,
            &old_manifest,
            &replacement_manifest,
            pinned_resources,
        ) {
            self.reload_failure_count = self.reload_failure_count.saturating_add(1);
            return Err(err);
        }
        if let Err(err) = self.check_module_bytes(&script_id, &replacement_bytes) {
            self.reload_failure_count = self.reload_failure_count.saturating_add(1);
            return Err(err);
        }
        if let Err(err) = replacement_manifest
            .check_host_compatibility(&self.config.engine_version, &self.config.script_api_version)
        {
            self.reload_failure_count = self.reload_failure_count.saturating_add(1);
            return Err(err);
        }

        // Preserve existing permission ceiling for mod-owned scripts across hot reload.
        let new_perms = match ScriptPermissions::from_request(
            &script_id,
            &replacement_manifest.permissions,
            &self.config.allowed_capabilities,
        ) {
            Ok(p) => {
                if matches!(old_owner, ScriptOwner::Mod { .. }) {
                    let old_perms = self.scripts[&script_id].permissions.clone();
                    if !p.granted().is_subset(old_perms.granted()) {
                        self.reload_failure_count = self.reload_failure_count.saturating_add(1);
                        return Err(ScriptError::CapabilityForbidden {
                            script_id,
                            reason:
                                "mod-owned script cannot escalate permissions during hot reload"
                                    .to_owned(),
                        });
                    }
                }
                p
            }
            Err(err) => {
                self.reload_failure_count = self.reload_failure_count.saturating_add(1);
                return Err(err);
            }
        };
        if !replacement_manifest.event_subscriptions.is_empty() {
            if let Err(err) = new_perms.require(&script_id, ScriptCapability::SubscribeEvents) {
                self.reload_failure_count = self.reload_failure_count.saturating_add(1);
                return Err(err);
            }
        }

        let mut new_ctx = ScriptContext::new(
            script_id.clone(),
            new_perms.clone(),
            self.config.max_script_logs_per_window,
            self.config.max_script_storage_bytes,
            replacement_manifest
                .execution_limits
                .max_fuel_per_call
                .map(|v| v.min(self.config.default_fuel_per_call))
                .unwrap_or(self.config.default_fuel_per_call),
            replacement_manifest
                .execution_limits
                .max_memory_bytes
                .map(|v| v.min(self.config.wasm_max_memory_bytes))
                .unwrap_or(self.config.wasm_max_memory_bytes),
            replacement_manifest
                .execution_limits
                .max_table_elements
                .map(|v| v.min(self.config.wasm_max_table_elements))
                .unwrap_or(self.config.wasm_max_table_elements),
        );
        new_ctx.current_tick = self.current_tick;
        new_ctx.approved_resources = replacement_manifest.resource_dependencies.clone();
        new_ctx.storage_snapshot = old_storage_snap;
        if let Some(ref cfg) = old_config {
            new_ctx.config_snapshot = cfg
                .values
                .iter()
                .map(|(k, v)| (k.clone(), json_value_to_string(v)))
                .collect();
        }

        // Flush any dirty storage on old runtime BEFORE switching.
        let _ = self.flush_script_storage(&script_id);

        // Prepare, load, and activate replacement while old script stays untouched.
        let mut new_rt = self.create_runtime(replacement_manifest.hot_reloadable)?;
        if let Err(err) = new_rt
            .prepare(&replacement_bytes, &new_ctx)
            .and_then(|()| new_rt.load(&mut new_ctx))
            .and_then(|()| new_rt.activate(&mut new_ctx))
        {
            let _ = new_rt.unload(&mut new_ctx);
            self.reload_failure_count = self.reload_failure_count.saturating_add(1);
            return Err(ScriptError::HotReloadFailed {
                script_id,
                reason: format!("replacement failed (previous script preserved): {err}"),
            });
        }

        // Swap atomically: cancel stale tasks, replace event subscriptions, drop old runtime.
        let cancelled_tasks = self.scheduler.cancel_script_tasks(&script_id);
        self.scheduler.reset_script_health(&script_id);
        self.events.remove_script(&script_id);
        for topic in &replacement_manifest.event_subscriptions {
            self.events
                .subscribe(script_id.clone(), topic.clone(), 0, false);
        }

        let prev_version = old_manifest.version;
        let new_version = replacement_manifest.version.clone();
        let new_digest = sha256_hex(&replacement_bytes);
        let config_preserved = old_config.is_some();

        if let Some(entry) = self.scripts.get_mut(&script_id) {
            if let Some(mut old_rt) = entry.runtime.take() {
                let _ = old_rt.unload(&mut entry.context);
            }
            entry.manifest = replacement_manifest;
            entry.module_bytes = replacement_bytes;
            entry.module_digest = new_digest.clone();
            entry.permissions = new_perms;
            entry.context = new_ctx;
            entry.runtime = Some(new_rt);
            entry.config_file = old_config;
            entry.state = ScriptLifecycleState::Active;
            entry.last_error = None;
        }
        self.reload_success_count = self.reload_success_count.saturating_add(1);

        Ok(ScriptReloadReport {
            script_id,
            previous_version: prev_version,
            new_version,
            new_module_digest: new_digest,
            config_preserved,
            cancelled_tasks,
        })
    }

    /// Flushes any dirty in-memory storage writes made via `hg_script_storage_set` atomically.
    pub fn flush_script_storage(&mut self, script_id: &ScriptId) -> ScriptResult<bool> {
        let dirty = self
            .scripts
            .get_mut(script_id)
            .and_then(|e| e.runtime.as_mut())
            .and_then(|rt| rt.take_dirty_storage());
        let Some(map) = dirty else {
            return Ok(false);
        };
        if let Some(ref storage) = self.storage {
            storage.save_kv_checked(script_id, script_id, &map)?;
        }
        if let Some(entry) = self.scripts.get_mut(script_id) {
            entry.context.storage_snapshot = map;
        }
        Ok(true)
    }

    /// Produces deterministic script compatibility metadata for multiplayer negotiation.
    pub fn compatibility_entries(&self) -> Vec<ScriptCompatibilityEntry> {
        self.scripts
            .values()
            .map(|s| ScriptCompatibilityEntry {
                id: s.manifest.id.clone(),
                version: s.manifest.version.clone(),
                script_api_version: s.manifest.script_api_version.to_string(),
                module_digest: s.module_digest.clone(),
            })
            .collect()
    }

    /// Produces a secret-redacted [`ScriptDiagnosticsSnapshot`] for telemetry.
    pub fn diagnostics_snapshot(&self) -> ScriptDiagnosticsSnapshot {
        let mut active_scripts = 0usize;
        let mut suspended_scripts = 0usize;
        let mut failed_scripts = 0usize;
        let mut total_fuel = 0u64;
        let mut total_mem = 0u64;
        let mut total_dur_us = 0u64;
        let mut total_denials = 0u64;
        let mut scripts = Vec::with_capacity(self.scripts.len());

        for (id, entry) in &self.scripts {
            match entry.state {
                ScriptLifecycleState::Active => active_scripts += 1,
                ScriptLifecycleState::Suspended => suspended_scripts += 1,
                ScriptLifecycleState::Failed => failed_scripts += 1,
                _ => {}
            }
            let usage = entry
                .runtime
                .as_ref()
                .map(|r| r.usage())
                .unwrap_or_default();
            let acc = self.scheduler.accounting_of(id);
            total_fuel = total_fuel.saturating_add(usage.fuel_consumed);
            total_mem = total_mem.saturating_add(usage.logical_memory_bytes);
            total_dur_us = total_dur_us.saturating_add(acc.total_duration_us);
            total_denials = total_denials.saturating_add(usage.capability_denials);

            scripts.push(ScriptStatusSnapshot {
                id: id.clone(),
                version: entry.manifest.version.clone(),
                owner: entry.owner.clone(),
                runtime: entry.manifest.runtime,
                state: entry.state,
                fuel_consumed: usage.fuel_consumed,
                logical_memory_bytes_estimate: usage.logical_memory_bytes,
                trap_count: usage.trap_count,
                capability_denials: usage.capability_denials,
                tasks_executed: acc.tasks_executed,
                total_duration_us: acc.total_duration_us,
                budget_exceeded_count: acc.budget_exceeded_count,
                event_subscriptions: self.events.subscription_count_for(id),
                last_error: entry.last_error.clone(),
            });
        }

        ScriptDiagnosticsSnapshot {
            loaded_scripts: self.scripts.len(),
            active_scripts,
            suspended_scripts,
            failed_scripts,
            total_fuel_consumed: total_fuel,
            total_logical_memory_bytes_estimate: total_mem,
            total_execution_duration_us: total_dur_us,
            scheduler_queue_depth: self.scheduler.queue_len(),
            event_queue_depth: self.events.queue_len(),
            event_dispatch_count: self.events.total_dispatched(),
            reload_success_count: self.reload_success_count,
            reload_failure_count: self.reload_failure_count,
            capability_denial_count: total_denials,
            scripts,
            recent_lifecycle_events: self.lifecycle_history.iter().cloned().collect(),
        }
    }

    fn ingest_deferred_requests(&mut self, script_id: &ScriptId) {
        let reqs = self
            .scripts
            .get_mut(script_id)
            .and_then(|e| e.runtime.as_mut())
            .map(|rt| rt.drain_deferred_requests())
            .unwrap_or_default();
        if reqs.is_empty() {
            return;
        }
        let (prio, fuel) = match self.scripts.get(script_id) {
            Some(e) => (
                e.manifest.execution_limits.priority,
                e.context.fuel_per_call,
            ),
            None => return,
        };
        for req in reqs {
            if self
                .scheduler
                .enqueue(
                    script_id.clone(),
                    prio,
                    ScriptTaskKind::Deferred {
                        tag: req.tag,
                        payload: req.payload,
                    },
                    fuel,
                )
                .is_err()
            {
                tracing::warn!(target: "hg_scripting_engine", script_id = %script_id, "Dropped deferred task request: scheduler queue full");
                break;
            }
        }
    }

    fn apply_failure_policy(&mut self, script_id: &ScriptId, policy: FailurePolicy, reason: &str) {
        match policy {
            FailurePolicy::Suspend => {
                let _ = self.suspend_script(script_id, Some(reason.to_owned()));
            }
            FailurePolicy::Fail => {
                self.scheduler.cancel_script_tasks(script_id);
                self.events.remove_script(script_id);
                let _ = self.set_state(
                    script_id,
                    ScriptLifecycleState::Failed,
                    Some(reason.to_owned()),
                );
            }
            FailurePolicy::Cooldown | FailurePolicy::Isolate => {
                // Cooldown already recorded in scheduler accounting; keep script isolated.
            }
        }
    }

    fn create_runtime(&self, hot_reloadable: bool) -> ScriptResult<Box<dyn ScriptRuntime>> {
        #[cfg(feature = "wasm-runtime")]
        {
            Ok(Box::new(WasmScriptRuntime::new(
                Arc::clone(&self.wasm_engine),
                hot_reloadable,
            )))
        }
        #[cfg(not(feature = "wasm-runtime"))]
        {
            let _ = hot_reloadable;
            Err(ScriptError::InvalidConfig {
                field: "runtime",
                message: "wasm-runtime feature is disabled in this build".to_owned(),
            })
        }
    }

    fn set_state(
        &mut self,
        script_id: &ScriptId,
        next: ScriptLifecycleState,
        reason: Option<String>,
    ) -> ScriptResult<()> {
        let prev = {
            let entry = self
                .scripts
                .get_mut(script_id)
                .ok_or_else(|| ScriptError::ScriptNotFound(script_id.clone()))?;
            let old = entry.state;
            entry.state = old.transition(script_id, next)?;
            old
        };
        self.record_transition(script_id, prev, next, reason);
        Ok(())
    }

    fn mark_failed(&mut self, script_id: &ScriptId, err: &ScriptError) {
        if let Some(entry) = self.scripts.get_mut(script_id) {
            let prev = entry.state;
            entry.state = ScriptLifecycleState::Failed;
            entry.last_error = Some(err.to_string());
            self.record_transition(
                script_id,
                prev,
                ScriptLifecycleState::Failed,
                Some(err.to_string()),
            );
        }
    }

    fn record_transition(
        &mut self,
        script_id: &ScriptId,
        from: ScriptLifecycleState,
        to: ScriptLifecycleState,
        reason: Option<String>,
    ) {
        if self.lifecycle_history.len() >= MAX_LIFECYCLE_HISTORY {
            self.lifecycle_history.pop_front();
        }
        self.lifecycle_history.push_back(ScriptLifecycleEvent {
            script_id: script_id.clone(),
            from,
            to,
            reason,
        });
    }
}

/// Report summarizing one cooperative [`ScriptingEngine::step_tick`] cycle.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TickStepReport {
    /// Total tasks executed during this tick.
    pub tasks_run: usize,
    /// Aggregate fuel consumed across all executed tasks.
    pub total_fuel_spent: u64,
    /// Tasks skipped due to bounded scheduler queue capacity.
    pub queue_dropped: usize,
    /// Isolated per-script errors recorded during this tick.
    pub errors: Vec<(ScriptId, String)>,
}

fn json_value_to_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

struct ScriptPerfGauges {
    active_scripts: Gauge,
    loaded_scripts: Gauge,
    failed_scripts: Gauge,
    total_fuel_consumed: Gauge,
    total_logical_memory_bytes: Gauge,
    total_execution_duration_us: Gauge,
    scheduler_queue_depth: Gauge,
    event_dispatch_count: Gauge,
    reload_success_count: Gauge,
    reload_failure_count: Gauge,
    capability_denial_count: Gauge,
}

/// Managed `hg-core::Subsystem` wrapping [`ScriptingEngine`].
pub struct ScriptingEngineSubsystem {
    engine: ScriptingEngine,
    reserved_bytes: u64,
    perf_gauges: Option<ScriptPerfGauges>,
}

impl ScriptingEngineSubsystem {
    /// Creates a new subsystem with validated `config`.
    pub fn new(config: ScriptingEngineConfig) -> ScriptResult<Self> {
        Ok(Self {
            engine: ScriptingEngine::new(config)?,
            reserved_bytes: 0,
            perf_gauges: None,
        })
    }

    /// Creates a new subsystem sharing the `wasmi::Engine` owned by `mod_engine`.
    #[cfg(feature = "wasm-runtime")]
    pub fn with_shared_mod_wasm_engine(
        config: ScriptingEngineConfig,
        mod_engine: &ModEngine,
    ) -> ScriptResult<Self> {
        Ok(Self {
            engine: ScriptingEngine::with_shared_mod_wasm_engine(config, mod_engine)?,
            reserved_bytes: 0,
            perf_gauges: None,
        })
    }

    /// Immutable access to the inner [`ScriptingEngine`].
    pub const fn scripting_engine(&self) -> &ScriptingEngine {
        &self.engine
    }

    /// Mutable access to the inner [`ScriptingEngine`].
    pub fn scripting_engine_mut(&mut self) -> &mut ScriptingEngine {
        &mut self.engine
    }

    /// Redacted [`ScriptDiagnosticsSnapshot`].
    pub fn diagnostics_snapshot(&self) -> ScriptDiagnosticsSnapshot {
        self.engine.diagnostics_snapshot()
    }

    fn sync_gauges(&mut self, ctx: &mut SubsystemContext<'_>) {
        if self.perf_gauges.is_none() {
            if let Some(diag) = ctx.diagnostics.as_deref() {
                let reg = diag.registry();
                self.perf_gauges = Some(ScriptPerfGauges {
                    active_scripts: reg.gauge("hg.script.active_scripts", &[]),
                    loaded_scripts: reg.gauge("hg.script.loaded_scripts", &[]),
                    failed_scripts: reg.gauge("hg.script.failed_scripts", &[]),
                    total_fuel_consumed: reg.gauge("hg.script.total_fuel_consumed", &[]),
                    total_logical_memory_bytes: reg.gauge_with_unit(
                        "hg.script.logical_memory_bytes_estimate",
                        &[],
                        "bytes",
                    ),
                    total_execution_duration_us: reg.gauge_with_unit(
                        "hg.script.execution_duration_us",
                        &[],
                        "us",
                    ),
                    scheduler_queue_depth: reg.gauge("hg.script.queue_depth", &[]),
                    event_dispatch_count: reg.gauge("hg.script.event_dispatch_count", &[]),
                    reload_success_count: reg.gauge("hg.script.reload_success_count", &[]),
                    reload_failure_count: reg.gauge("hg.script.reload_failure_count", &[]),
                    capability_denial_count: reg.gauge("hg.script.capability_denial_count", &[]),
                });
            }
        }
        if let Some(g) = self.perf_gauges.as_ref() {
            let snap = self.engine.diagnostics_snapshot();
            g.active_scripts.set(snap.active_scripts as f64);
            g.loaded_scripts.set(snap.loaded_scripts as f64);
            g.failed_scripts.set(snap.failed_scripts as f64);
            g.total_fuel_consumed.set(snap.total_fuel_consumed as f64);
            g.total_logical_memory_bytes
                .set(snap.total_logical_memory_bytes_estimate as f64);
            g.total_execution_duration_us
                .set(snap.total_execution_duration_us as f64);
            g.scheduler_queue_depth
                .set(snap.scheduler_queue_depth as f64);
            g.event_dispatch_count.set(snap.event_dispatch_count as f64);
            g.reload_success_count.set(snap.reload_success_count as f64);
            g.reload_failure_count.set(snap.reload_failure_count as f64);
            g.capability_denial_count
                .set(snap.capability_denial_count as f64);
        }
    }
}

const SCRIPTING_DEPS: &[SubsystemId] = &[hg_mod_engine::MOD_ENGINE_SUBSYSTEM_ID];

impl ScriptingEngineSubsystem {
    fn refresh_budget(&mut self, ctx: &SubsystemContext<'_>) {
        if let Some(memory) = ctx.memory {
            if self.reserved_bytes > 0 {
                memory.release_raw(SCRIPTING_ENGINE_SUBSYSTEM_ID, self.reserved_bytes);
                self.reserved_bytes = 0;
            }
            let bytes = self
                .engine
                .diagnostics_snapshot()
                .total_logical_memory_bytes_estimate;
            if bytes > 0
                && memory
                    .try_reserve_raw(SCRIPTING_ENGINE_SUBSYSTEM_ID, bytes)
                    .is_ok()
            {
                self.reserved_bytes = bytes;
            }
        }
    }
}

impl Subsystem for ScriptingEngineSubsystem {
    fn descriptor(&self) -> SubsystemDescriptor {
        SubsystemDescriptor {
            id: SCRIPTING_ENGINE_SUBSYSTEM_ID,
            dependencies: SCRIPTING_DEPS,
            update_priority: 29,
        }
    }

    fn init(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.refresh_budget(ctx);
        self.sync_gauges(ctx);
        Ok(())
    }

    fn start(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.refresh_budget(ctx);
        self.sync_gauges(ctx);
        Ok(())
    }

    fn fixed_update(&mut self, ctx: &mut SubsystemContext<'_>, _dt: Duration) -> EngineResult<()> {
        let _report = self.engine.step_tick(ctx.tick_index);
        self.refresh_budget(ctx);
        self.sync_gauges(ctx);
        Ok(())
    }

    fn shutdown(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.engine.shutdown_all();
        if let Some(memory) = ctx.memory {
            if self.reserved_bytes > 0 {
                memory.release_raw(SCRIPTING_ENGINE_SUBSYSTEM_ID, self.reserved_bytes);
                self.reserved_bytes = 0;
            }
        }
        self.sync_gauges(ctx);
        Ok(())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
