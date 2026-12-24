//! Central [`ModEngine`] orchestrator and `hg-core::Subsystem` integration.

use std::any::Any;
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
#[cfg(feature = "wasm-runtime")]
use std::sync::Arc;
use std::time::{Duration, Instant};

use hg_core::{
    EngineError, EngineResult, Subsystem, SubsystemContext, SubsystemDescriptor, SubsystemId,
};
use hg_performance::Gauge;
use hg_resource::{AssetId, ResourceRegistry};

use crate::config::ModEngineConfig;
use crate::dependency::resolve_dependencies;
use crate::diagnostics::{ModEngineDiagnosticsSnapshot, ModStatusSnapshot};
use crate::error::{ModError, ModResult};
use crate::events::{DispatchReport, EventDisposition, ModEvent, ModEventDispatcher};
use crate::hot_reload::{validate_hot_reload_eligibility, HotReloadReport};
use crate::identity::ModId;
use crate::lifecycle::{ModLifecycleEvent, ModState};
use crate::manifest::ModRuntimeKind;
use crate::networking::ModCompatibilityList;
use crate::package::{
    discover_packages, discover_packages_isolated, ensure_package_trust, ModPackage,
};
use crate::permissions::{ModCapability, ModPermissions};
use crate::resources::{register_package_assets, unregister_mod_assets};
use crate::runtime::declarative::DeclarativeRuntime;
#[cfg(feature = "wasm-runtime")]
use crate::runtime::wasm::{create_shared_wasm_engine, WasmModRuntime};
use crate::runtime::{ModContext, ModRuntime};
use crate::storage::ModStorage;

/// Stable [`SubsystemId`] used when mounting [`ModEngineSubsystem`] into `hg-core::Engine`.
pub const MOD_ENGINE_SUBSYSTEM_ID: SubsystemId = SubsystemId::new("hg_mod_engine");
/// Bounded ring capacity for recent lifecycle events in diagnostics.
pub const MAX_LIFECYCLE_HISTORY: usize = 128;

struct ManagedMod {
    package: ModPackage,
    state: ModState,
    permissions: ModPermissions,
    context: ModContext,
    runtime: Option<Box<dyn ModRuntime>>,
    owned_resources: Vec<AssetId>,
    load_duration_us: u64,
    last_error: Option<String>,
}

/// Core HG Mod Engine managing discovery, validation, dependency resolution, sandboxing,
/// permissions, isolated storage, events, resource ownership, hot reload, and diagnostics.
pub struct ModEngine {
    config: ModEngineConfig,
    storage: Option<ModStorage>,
    mods: BTreeMap<ModId, ManagedMod>,
    load_order: Vec<ModId>,
    events: ModEventDispatcher,
    lifecycle_history: VecDeque<ModLifecycleEvent>,
    discovery_failures: VecDeque<(String, String)>,
    dependency_resolution_us: u64,
    last_load_duration_us: u64,
    current_tick: u64,
    #[cfg(feature = "wasm-runtime")]
    wasm_engine: Arc<wasmi::Engine>,
}

impl ModEngine {
    /// Creates and validates a new [`ModEngine`].
    pub fn new(config: ModEngineConfig) -> ModResult<Self> {
        let cfg = config.validate()?;
        let storage = if let Some(ref root) = cfg.mods_root {
            Some(ModStorage::new(
                &root.join("storage"),
                crate::storage::MAX_MOD_DATA_FILE_BYTES,
            )?)
        } else {
            None
        };
        let events = ModEventDispatcher::new(cfg.event_queue_capacity, cfg.max_event_recursion);
        #[cfg(feature = "wasm-runtime")]
        let wasm_engine = Arc::new(create_shared_wasm_engine()?);
        Ok(Self {
            config: cfg,
            storage,
            mods: BTreeMap::new(),
            load_order: Vec::new(),
            events,
            lifecycle_history: VecDeque::with_capacity(MAX_LIFECYCLE_HISTORY),
            discovery_failures: VecDeque::new(),
            dependency_resolution_us: 0,
            last_load_duration_us: 0,
            current_tick: 0,
            #[cfg(feature = "wasm-runtime")]
            wasm_engine,
        })
    }

    /// Returns the active validated configuration.
    pub const fn config(&self) -> &ModEngineConfig {
        &self.config
    }

    /// Immutable reference to the isolated per-mod storage manager, if configured.
    pub const fn storage(&self) -> Option<&ModStorage> {
        self.storage.as_ref()
    }

    /// Deterministic resolved load order of registered mods.
    pub fn load_order(&self) -> &[ModId] {
        &self.load_order
    }

    /// Returns the current lifecycle state of `mod_id`, if registered.
    pub fn state_of(&self, mod_id: &ModId) -> Option<ModState> {
        self.mods.get(mod_id).map(|m| m.state)
    }

    /// Returns the host-granted immutable permissions of `mod_id`, if registered.
    pub fn permissions_of(&self, mod_id: &ModId) -> Option<&ModPermissions> {
        self.mods.get(mod_id).map(|m| &m.permissions)
    }

    /// Returns the validated manifest of `mod_id`, if registered.
    pub fn manifest_of(&self, mod_id: &ModId) -> Option<&crate::manifest::ModManifest> {
        self.mods.get(mod_id).map(|m| &m.package.manifest)
    }

    /// Returns a cloned handle to the shared fuel-metered [`wasmi::Engine`] so companion
    /// engines (such as `hg-scripting-engine`) can reuse a single VM instance.
    #[cfg(feature = "wasm-runtime")]
    pub fn shared_wasm_engine(&self) -> Arc<wasmi::Engine> {
        Arc::clone(&self.wasm_engine)
    }

    /// Registers a pre-validated [`ModPackage`] in [`ModState::Validated`].
    pub fn register_package(&mut self, package: ModPackage) -> ModResult<ModId> {
        let mod_id = package.manifest.id.clone();
        ensure_package_trust(&self.config, mod_id.as_str(), package.is_signed())?;
        if self.mods.contains_key(&mod_id) {
            return Err(ModError::DuplicateMod(mod_id));
        }
        if self.mods.len() >= self.config.max_mods {
            return Err(ModError::CapacityExceeded {
                kind: "mods",
                limit: self.config.max_mods,
            });
        }
        package
            .manifest
            .check_host_compatibility(&self.config.engine_version, &self.config.mod_api_version)?;
        let permissions = ModPermissions::from_request(
            &mod_id,
            &package.manifest.permissions,
            &self.config.allowed_capabilities,
        )?;
        let context = ModContext::new(
            mod_id.clone(),
            permissions.clone(),
            self.config.engine_version.clone(),
            self.config.mod_api_version.clone(),
            self.config.max_mod_logs_per_window,
        );
        self.record_transition(&mod_id, ModState::Discovered, ModState::Validated, None);
        self.mods.insert(
            mod_id.clone(),
            ManagedMod {
                package,
                state: ModState::Validated,
                permissions,
                context,
                runtime: None,
                owned_resources: Vec::new(),
                load_duration_us: 0,
                last_error: None,
            },
        );
        Ok(mod_id)
    }

    /// Discovers, validates, and registers all `.hgmod` packages and dev dirs beneath `root`.
    pub fn discover_from_dir(&mut self, root: &Path) -> ModResult<Vec<ModId>> {
        let packages = discover_packages(root, &self.config)?;
        let mut ids = Vec::with_capacity(packages.len());
        for pkg in packages {
            ids.push(self.register_package(pkg)?);
        }
        Ok(ids)
    }

    /// Discovers and registers valid packages beneath `root`, isolating malformed or rejected
    /// packages into redacted diagnostic records rather than aborting valid mods.
    pub fn discover_from_dir_isolated(&mut self, root: &Path) -> ModResult<(Vec<ModId>, usize)> {
        let (packages, disc_failures) = discover_packages_isolated(root, &self.config)?;
        let mut failure_count = 0usize;
        for (label, err) in disc_failures {
            tracing::warn!(target: "hg_mod_engine", package = %label, error = %err, "Isolated invalid mod package during discovery");
            self.record_discovery_failure(label, err.to_string());
            failure_count += 1;
        }
        let mut ids = Vec::with_capacity(packages.len());
        for pkg in packages {
            let label = pkg.manifest.id.as_str().to_owned();
            match self.register_package(pkg) {
                Ok(id) => ids.push(id),
                Err(err) => {
                    tracing::warn!(target: "hg_mod_engine", package = %label, error = %err, "Isolated rejected mod package during registration");
                    self.record_discovery_failure(label, err.to_string());
                    failure_count += 1;
                }
            }
        }
        Ok((ids, failure_count))
    }

    /// Returns redacted discovery failure records `(entry_name_or_mod_id, reason)`.
    pub fn discovery_failures(&self) -> Vec<(String, String)> {
        self.discovery_failures.iter().cloned().collect()
    }

    /// Resolves dependencies across all currently registered mods deterministically and
    /// transitions them to [`ModState::Resolved`].
    pub fn resolve_all(&mut self) -> ModResult<Vec<ModId>> {
        let start = Instant::now();
        let manifests: Vec<_> = self
            .mods
            .values()
            .map(|m| m.package.manifest.clone())
            .collect();
        let plan = resolve_dependencies(&manifests)?;
        self.dependency_resolution_us = start.elapsed().as_micros() as u64;
        let mut transitions = Vec::new();
        for id in &plan.load_order {
            if let Some(m) = self.mods.get_mut(id) {
                if matches!(m.state, ModState::Validated | ModState::Unloaded) {
                    let prev = m.state;
                    let next = prev.transition(id, ModState::Resolved)?;
                    m.state = next;
                    transitions.push((id.clone(), prev, next));
                }
            }
        }
        for (id, prev, next) in transitions {
            self.record_transition(&id, prev, next, None);
        }
        self.load_order = plan.load_order.clone();
        Ok(plan.load_order)
    }

    /// Prepares, loads, registers owned resources, subscribes events, and activates all
    /// resolved mods in deterministic topological order.
    ///
    /// Failures in an individual mod are isolated: that mod transitions to [`ModState::Failed`]
    /// with rollback cleanup while unrelated mods continue normally.
    pub fn activate_all(
        &mut self,
        resources: Option<&mut ResourceRegistry>,
    ) -> Vec<(ModId, ModError)> {
        let batch_start = Instant::now();
        let order = self.load_order.clone();
        let mut failures = Vec::new();
        let mut resources_opt = resources;

        for id in order {
            let res_ref = resources_opt.as_deref_mut();
            if let Err(err) = self.activate_single(&id, res_ref) {
                failures.push((id, err));
            }
        }
        self.last_load_duration_us = batch_start.elapsed().as_micros() as u64;
        failures
    }

    /// Executes `Resolved → Prepared → Loaded → Active` for a single mod with rollback.
    pub fn activate_single(
        &mut self,
        mod_id: &ModId,
        mut resources: Option<&mut ResourceRegistry>,
    ) -> ModResult<()> {
        let start = Instant::now();
        let (package, permissions, mut context, prev_state) = {
            let entry = self
                .mods
                .get(mod_id)
                .ok_or_else(|| ModError::ModNotFound(mod_id.clone()))?;
            (
                entry.package.clone(),
                entry.permissions.clone(),
                entry.context.clone(),
                entry.state,
            )
        };
        context.current_tick = self.current_tick;

        // 1. Transition to Prepared & initialize per-mod config if storage exists.
        if prev_state != ModState::Resolved {
            return Err(ModError::InvalidTransition {
                mod_id: mod_id.clone(),
                from: prev_state,
                to: ModState::Prepared,
            });
        }
        if let (Some(storage), Some(schema)) = (&self.storage, &package.manifest.config_schema) {
            if let Err(err) = storage.load_or_init_config(mod_id, schema, None) {
                self.mark_failed(mod_id, &err);
                return Err(err);
            }
        }
        let mut runtime = match self.create_runtime(package.manifest.runtime) {
            Ok(rt) => rt,
            Err(err) => {
                self.mark_failed(mod_id, &err);
                return Err(err);
            }
        };
        if let Err(err) = runtime.prepare(&package, &context) {
            self.mark_failed(mod_id, &err);
            return Err(err);
        }
        self.set_state(mod_id, ModState::Prepared, None)?;

        // 2. Load runtime & register namespaced assets (rollback on failure).
        if let Err(err) = runtime.load(&package, &mut context) {
            let _ = runtime.unload(&mut context);
            self.mark_failed(mod_id, &err);
            return Err(err);
        }
        let mut registered_assets = Vec::new();
        if let Some(reg) = resources.as_deref_mut() {
            match register_package_assets(reg, &package, &permissions) {
                Ok(ids) => registered_assets = ids,
                Err(err) => {
                    let _ = runtime.unload(&mut context);
                    self.mark_failed(mod_id, &err);
                    return Err(err);
                }
            }
        }
        self.set_state(mod_id, ModState::Loaded, None)?;

        // 3. Activate runtime & attach event subscriptions (rollback on failure).
        if let Err(err) = runtime.activate(&mut context) {
            let _ = runtime.unload(&mut context);
            if let Some(reg) = resources.as_deref_mut() {
                let _ = unregister_mod_assets(reg, mod_id);
            }
            self.mark_failed(mod_id, &err);
            return Err(err);
        }

        if !package.manifest.entry_points.event_subscriptions.is_empty() {
            if let Err(err) = permissions.require(mod_id, ModCapability::SubscribeEvents) {
                let _ = runtime.unload(&mut context);
                if let Some(reg) = resources {
                    let _ = unregister_mod_assets(reg, mod_id);
                }
                self.mark_failed(mod_id, &err);
                return Err(err);
            }
            for topic in &package.manifest.entry_points.event_subscriptions {
                self.events
                    .subscribe(mod_id.clone(), topic.clone(), 0, false);
            }
        }

        let elapsed_us = start.elapsed().as_micros() as u64;
        if let Some(entry) = self.mods.get_mut(mod_id) {
            entry.runtime = Some(runtime);
            entry.context = context;
            entry.owned_resources = registered_assets;
            entry.load_duration_us = elapsed_us;
            entry.last_error = None;
        }
        self.set_state(mod_id, ModState::Active, None)?;
        Ok(())
    }

    /// Dispatches a typed [`ModEvent`] deterministically across active subscribed mods.
    ///
    /// Failures/traps in one mod are isolated and reported in [`DispatchReport::errors`].
    pub fn dispatch_event(&mut self, event: &ModEvent) -> ModResult<DispatchReport> {
        let tick = self.current_tick;
        let mods_ptr = &mut self.mods;
        self.events.dispatch_immediate(event, |sub, ev| {
            let Some(entry) = mods_ptr.get_mut(&sub.owner) else {
                return Ok(EventDisposition::Continue);
            };
            if entry.state != ModState::Active {
                return Ok(EventDisposition::Continue);
            }
            entry.context.current_tick = tick;
            let Some(rt) = entry.runtime.as_mut() else {
                return Ok(EventDisposition::Continue);
            };
            match rt.on_event(ev, &mut entry.context) {
                Ok(()) => Ok(EventDisposition::Continue),
                Err(err) => {
                    entry.last_error = Some(err.to_string());
                    Err(err)
                }
            }
        })
    }

    /// Enqueues a [`ModEvent`] onto the bounded queue for deferred dispatch via
    /// [`Self::drain_queued_events`].
    pub fn enqueue_event(&mut self, event: ModEvent) -> ModResult<()> {
        self.events.enqueue(event)
    }

    /// Drains up to `max_events` queued events and dispatches each deterministically.
    pub fn drain_queued_events(&mut self, max_events: usize) -> Vec<DispatchReport> {
        let mut reports = Vec::new();
        for _ in 0..max_events {
            let Some(ev) = self.events.pop_next() else {
                break;
            };
            match self.dispatch_event(&ev) {
                Ok(r) => reports.push(r),
                Err(e) => {
                    tracing::warn!(target: "hg_mod_engine", error = %e, "Queued mod event dispatch stopped");
                    break;
                }
            }
        }
        reports
    }

    /// Advances the simulation tick counter and dispatches a [`ModEvent::Tick`] event.
    pub fn step_tick(&mut self, tick: u64) -> ModResult<DispatchReport> {
        self.current_tick = tick;
        self.dispatch_event(&ModEvent::Tick { tick })
    }

    /// Performs safe scoped hot reload for `replacement` while keeping the currently active
    /// mod live until replacement preparation and loading succeed.
    pub fn hot_reload(
        &mut self,
        replacement: ModPackage,
        resources: Option<&mut ResourceRegistry>,
    ) -> ModResult<HotReloadReport> {
        let mod_id = replacement.manifest.id.clone();
        ensure_package_trust(&self.config, mod_id.as_str(), replacement.is_signed())?;
        let (old_pkg, old_state, old_resources_len) = {
            let entry = self
                .mods
                .get(&mod_id)
                .ok_or_else(|| ModError::ModNotFound(mod_id.clone()))?;
            (
                entry.package.clone(),
                entry.state,
                entry.owned_resources.len(),
            )
        };
        if old_state != ModState::Active {
            return Err(ModError::HotReloadFailed {
                mod_id,
                reason: format!("mod must be Active to hot reload (state: {old_state:?})"),
            });
        }
        validate_hot_reload_eligibility(&old_pkg, &replacement)?;
        replacement
            .manifest
            .check_host_compatibility(&self.config.engine_version, &self.config.mod_api_version)?;

        let new_perms = ModPermissions::from_request(
            &mod_id,
            &replacement.manifest.permissions,
            &self.config.allowed_capabilities,
        )?;
        // Enforce SubscribeEvents before preparing or mutating any active state.
        if !replacement
            .manifest
            .entry_points
            .event_subscriptions
            .is_empty()
        {
            new_perms.require(&mod_id, ModCapability::SubscribeEvents)?;
        }
        let mut new_ctx = ModContext::new(
            mod_id.clone(),
            new_perms.clone(),
            self.config.engine_version.clone(),
            self.config.mod_api_version.clone(),
            self.config.max_mod_logs_per_window,
        );
        new_ctx.current_tick = self.current_tick;

        // Validate updated dependency graph with replacement substituted BEFORE touching active mod.
        let mut candidate_manifests: Vec<_> = self
            .mods
            .values()
            .filter(|m| m.package.manifest.id != mod_id)
            .map(|m| m.package.manifest.clone())
            .collect();
        candidate_manifests.push(replacement.manifest.clone());
        let _ = resolve_dependencies(&candidate_manifests)?;

        // Prepare & load replacement completely while old mod remains active.
        let mut new_rt = self.create_runtime(replacement.manifest.runtime)?;
        new_rt.prepare(&replacement, &new_ctx)?;
        new_rt.load(&replacement, &mut new_ctx)?;
        if let Err(err) = new_rt.activate(&mut new_ctx) {
            let _ = new_rt.unload(&mut new_ctx);
            return Err(ModError::HotReloadFailed {
                mod_id,
                reason: format!("replacement activation failed (old mod preserved): {err}"),
            });
        }

        // Swap owned resources cleanly: abort BEFORE mutating active mod if old assets are pinned.
        let mut new_asset_ids = Vec::new();
        if let Some(reg) = resources {
            if let Err(err) = unregister_mod_assets(reg, &mod_id) {
                let _ = new_rt.unload(&mut new_ctx);
                return Err(ModError::HotReloadFailed {
                    mod_id,
                    reason: format!(
                        "cannot remove previous owned resources (old mod preserved): {err}"
                    ),
                });
            }
            match register_package_assets(reg, &replacement, &new_perms) {
                Ok(ids) => new_asset_ids = ids,
                Err(err) => {
                    let old_perms = self.mods[&mod_id].permissions.clone();
                    let rollback_note = match register_package_assets(reg, &old_pkg, &old_perms) {
                        Ok(restored) => {
                            if let Some(entry) = self.mods.get_mut(&mod_id) {
                                entry.owned_resources = restored;
                            }
                            "old assets restored".to_owned()
                        }
                        Err(rb_err) => {
                            tracing::error!(target: "hg_mod_engine", mod_id = %mod_id, error = %rb_err, "Hot reload asset rollback failed");
                            if let Some(entry) = self.mods.get_mut(&mod_id) {
                                entry.owned_resources.clear();
                                entry.last_error =
                                    Some(format!("hot reload rollback failed: {rb_err}"));
                            }
                            format!("ASSET ROLLBACK FAILED: {rb_err}")
                        }
                    };
                    let _ = new_rt.unload(&mut new_ctx);
                    return Err(ModError::HotReloadFailed {
                        mod_id,
                        reason: format!("asset re-registration failed ({rollback_note}): {err}"),
                    });
                }
            }
        }

        // Unload old runtime and replace subscriptions atomically.
        self.events.remove_owner(&mod_id);
        for topic in &replacement.manifest.entry_points.event_subscriptions {
            self.events
                .subscribe(mod_id.clone(), topic.clone(), 0, false);
        }
        let prev_version = old_pkg.manifest.version;
        let new_version = replacement.manifest.version.clone();
        let new_digest = replacement.package_digest.clone();
        let new_assets_len = new_asset_ids.len();

        if let Some(entry) = self.mods.get_mut(&mod_id) {
            if let Some(mut old_rt) = entry.runtime.take() {
                let _ = old_rt.unload(&mut entry.context);
            }
            entry.package = replacement;
            entry.permissions = new_perms;
            entry.context = new_ctx;
            entry.runtime = Some(new_rt);
            entry.owned_resources = new_asset_ids;
            entry.last_error = None;
        }

        Ok(HotReloadReport {
            mod_id,
            previous_version: prev_version,
            new_version,
            new_digest,
            removed_resources: old_resources_len,
            registered_resources: new_assets_len,
        })
    }

    /// Unloads a single mod cleanly, removing event subscriptions and owned resources.
    pub fn unload_mod(
        &mut self,
        mod_id: &ModId,
        resources: Option<&mut ResourceRegistry>,
    ) -> ModResult<()> {
        let state = self
            .mods
            .get(mod_id)
            .ok_or_else(|| ModError::ModNotFound(mod_id.clone()))?
            .state;
        if state == ModState::Unloaded {
            return Ok(());
        }
        if state.can_transition_to(ModState::Unloading) {
            let _ = self.set_state(mod_id, ModState::Unloading, None);
        }
        self.events.remove_owner(mod_id);
        if let Some(reg) = resources {
            let _ = unregister_mod_assets(reg, mod_id);
        }
        if let Some(entry) = self.mods.get_mut(mod_id) {
            if let Some(mut rt) = entry.runtime.take() {
                let _ = rt.unload(&mut entry.context);
            }
            entry.owned_resources.clear();
        }
        let _ = self.set_state(mod_id, ModState::Unloaded, None);
        Ok(())
    }

    /// Unloads all mods in **reverse** dependency load order.
    pub fn shutdown_all(&mut self, mut resources: Option<&mut ResourceRegistry>) {
        let rev: Vec<ModId> = self.load_order.iter().rev().cloned().collect();
        for id in rev {
            let _ = self.unload_mod(&id, resources.as_deref_mut());
        }
        // Catch any registered mods not present in `load_order`.
        let remaining: Vec<ModId> = self.mods.keys().cloned().collect();
        for id in remaining {
            let _ = self.unload_mod(&id, resources.as_deref_mut());
        }
    }

    /// Builds a deterministic [`ModCompatibilityList`] for multiplayer session validation.
    pub fn compatibility_list(&self) -> ModResult<ModCompatibilityList> {
        let pkgs: Vec<ModPackage> = self.mods.values().map(|m| m.package.clone()).collect();
        ModCompatibilityList::from_packages(&pkgs)
    }

    /// Accesses a mod's runtime immutably (for inspection/tests).
    pub fn runtime_of(&self, mod_id: &ModId) -> Option<&dyn ModRuntime> {
        self.mods.get(mod_id).and_then(|m| m.runtime.as_deref())
    }

    /// Accesses a mod's runtime mutably (for draining logs or WASM smoke tests).
    pub fn runtime_of_mut(&mut self, mod_id: &ModId) -> Option<&mut (dyn ModRuntime + 'static)> {
        self.mods
            .get_mut(mod_id)
            .and_then(|m| m.runtime.as_deref_mut())
    }

    /// Exports a redacted [`ModEngineDiagnosticsSnapshot`].
    pub fn diagnostics_snapshot(&self) -> ModEngineDiagnosticsSnapshot {
        let mut active_mods = 0usize;
        let mut failed_mods = 0usize;
        let mut total_fuel = 0u64;
        let mut total_mem = 0u64;
        let mut total_res = 0usize;
        let mut mods = Vec::with_capacity(self.mods.len());

        let all_subs = self.events.matching_subscriptions("*");
        for entry in self.mods.values() {
            if entry.state == ModState::Active {
                active_mods += 1;
            } else if entry.state == ModState::Failed {
                failed_mods += 1;
            }
            let usage = entry
                .runtime
                .as_ref()
                .map(|r| r.usage())
                .unwrap_or_default();
            total_fuel = total_fuel.saturating_add(usage.fuel_consumed);
            total_mem = total_mem.saturating_add(usage.memory_bytes);
            total_res += entry.owned_resources.len();
            let event_subscriptions = all_subs
                .iter()
                .filter(|s| s.owner == entry.package.manifest.id)
                .count();
            mods.push(ModStatusSnapshot {
                id: entry.package.manifest.id.clone(),
                version: entry.package.manifest.version.clone(),
                runtime: entry.package.manifest.runtime,
                state: entry.state,
                load_duration_us: entry.load_duration_us,
                memory_bytes: usage.memory_bytes,
                fuel_consumed: usage.fuel_consumed,
                trap_count: usage.trap_count,
                owned_resources: entry.owned_resources.len(),
                event_subscriptions,
                last_error: entry.last_error.clone(),
            });
        }

        ModEngineDiagnosticsSnapshot {
            discovered_mods: self.mods.len(),
            installed_mods: self.mods.len(),
            active_mods,
            failed_mods,
            discovery_failures: self.discovery_failures.len(),
            dependency_resolution_us: self.dependency_resolution_us,
            last_load_duration_us: self.last_load_duration_us,
            total_fuel_consumed: total_fuel,
            total_memory_bytes: total_mem,
            event_queue_depth: self.events.queue_len(),
            total_resource_registrations: total_res,
            mods,
            recent_lifecycle_events: self.lifecycle_history.iter().cloned().collect(),
        }
    }

    fn create_runtime(&self, kind: ModRuntimeKind) -> ModResult<Box<dyn ModRuntime>> {
        match kind {
            ModRuntimeKind::Declarative => Ok(Box::new(DeclarativeRuntime::new())),
            #[cfg(feature = "wasm-runtime")]
            ModRuntimeKind::Wasm => Ok(Box::new(WasmModRuntime::new(
                Arc::clone(&self.wasm_engine),
                &self.config,
            ))),
            #[cfg(not(feature = "wasm-runtime"))]
            ModRuntimeKind::Wasm => Err(ModError::InvalidConfig {
                field: "runtime",
                message: "wasm-runtime feature is disabled in this build".to_owned(),
            }),
        }
    }

    fn set_state(
        &mut self,
        mod_id: &ModId,
        next: ModState,
        reason: Option<String>,
    ) -> ModResult<()> {
        let prev = {
            let entry = self
                .mods
                .get_mut(mod_id)
                .ok_or_else(|| ModError::ModNotFound(mod_id.clone()))?;
            let old = entry.state;
            entry.state = old.transition(mod_id, next)?;
            old
        };
        self.record_transition(mod_id, prev, next, reason);
        Ok(())
    }

    fn mark_failed(&mut self, mod_id: &ModId, err: &ModError) {
        if let Some(entry) = self.mods.get_mut(mod_id) {
            let prev = entry.state;
            entry.state = ModState::Failed;
            entry.last_error = Some(err.to_string());
            self.record_transition(mod_id, prev, ModState::Failed, Some(err.to_string()));
        }
    }

    fn record_discovery_failure(&mut self, label: String, reason: String) {
        if self.discovery_failures.len() >= MAX_LIFECYCLE_HISTORY {
            self.discovery_failures.pop_front();
        }
        self.discovery_failures.push_back((label, reason));
    }

    fn record_transition(
        &mut self,
        mod_id: &ModId,
        from: ModState,
        to: ModState,
        reason: Option<String>,
    ) {
        if self.lifecycle_history.len() >= MAX_LIFECYCLE_HISTORY {
            self.lifecycle_history.pop_front();
        }
        self.lifecycle_history.push_back(ModLifecycleEvent {
            mod_id: mod_id.clone(),
            from,
            to,
            reason,
        });
    }
}

struct ModPerfGauges {
    installed_mods: Gauge,
    discovered_mods: Gauge,
    active_mods: Gauge,
    failed_mods: Gauge,
    last_load_duration_us: Gauge,
    total_fuel_consumed: Gauge,
    total_memory_bytes: Gauge,
    event_queue_depth: Gauge,
    total_resource_registrations: Gauge,
    dependency_resolution_us: Gauge,
}

/// Managed `hg-core::Subsystem` wrapping [`ModEngine`].
///
/// ## `ResourceRegistry` Wiring Note
/// `hg-core::Subsystem` callbacks do not receive simultaneous mutable borrows to sibling
/// subsystems, so [`ModEngineSubsystem::start`] and [`ModEngineSubsystem::shutdown`] invoke
/// `activate_all(None)` / `shutdown_all(None)`. Hosts that need automatic mod-asset
/// registration inside `hg-resource::ResourceRegistry` should coordinate via
/// [`ModEngine::activate_all`] / [`ModEngine::shutdown_all`] directly (passing `Some(&mut reg)`).
pub struct ModEngineSubsystem {
    engine: ModEngine,
    reserved_bytes: u64,
    perf_gauges: Option<ModPerfGauges>,
}

impl ModEngineSubsystem {
    /// Creates a new subsystem with validated `config`.
    pub fn new(config: ModEngineConfig) -> ModResult<Self> {
        Ok(Self {
            engine: ModEngine::new(config)?,
            reserved_bytes: 0,
            perf_gauges: None,
        })
    }

    /// Immutable reference to the inner [`ModEngine`].
    pub const fn mod_engine(&self) -> &ModEngine {
        &self.engine
    }

    /// Mutable reference to the inner [`ModEngine`].
    pub fn mod_engine_mut(&mut self) -> &mut ModEngine {
        &mut self.engine
    }

    /// Captures a redacted [`ModEngineDiagnosticsSnapshot`].
    pub fn diagnostics_snapshot(&self) -> ModEngineDiagnosticsSnapshot {
        self.engine.diagnostics_snapshot()
    }

    fn sync_gauges(&mut self, ctx: &mut SubsystemContext<'_>) {
        if self.perf_gauges.is_none() {
            if let Some(diag) = ctx.diagnostics.as_deref() {
                let reg = diag.registry();
                self.perf_gauges = Some(ModPerfGauges {
                    installed_mods: reg.gauge("hg.mod.installed_mods", &[]),
                    discovered_mods: reg.gauge("hg.mod.discovered_mods", &[]),
                    active_mods: reg.gauge("hg.mod.active_mods", &[]),
                    failed_mods: reg.gauge("hg.mod.failed_mods", &[]),
                    last_load_duration_us: reg.gauge_with_unit(
                        "hg.mod.last_load_duration_us",
                        &[],
                        "us",
                    ),
                    total_fuel_consumed: reg.gauge("hg.mod.total_fuel_consumed", &[]),
                    total_memory_bytes: reg.gauge_with_unit(
                        "hg.mod.total_memory_bytes",
                        &[],
                        "bytes",
                    ),
                    event_queue_depth: reg.gauge("hg.mod.event_queue_depth", &[]),
                    total_resource_registrations: reg
                        .gauge("hg.mod.total_resource_registrations", &[]),
                    dependency_resolution_us: reg.gauge_with_unit(
                        "hg.mod.dependency_resolution_us",
                        &[],
                        "us",
                    ),
                });
            }
        }
        if let Some(g) = self.perf_gauges.as_ref() {
            let snap = self.engine.diagnostics_snapshot();
            g.installed_mods.set(snap.installed_mods as f64);
            g.discovered_mods.set(snap.discovered_mods as f64);
            g.active_mods.set(snap.active_mods as f64);
            g.failed_mods.set(snap.failed_mods as f64);
            g.last_load_duration_us
                .set(snap.last_load_duration_us as f64);
            g.total_fuel_consumed.set(snap.total_fuel_consumed as f64);
            g.total_memory_bytes.set(snap.total_memory_bytes as f64);
            g.event_queue_depth.set(snap.event_queue_depth as f64);
            g.total_resource_registrations
                .set(snap.total_resource_registrations as f64);
            g.dependency_resolution_us
                .set(snap.dependency_resolution_us as f64);
        }
    }

    fn refresh_budget(&mut self, ctx: &SubsystemContext<'_>) {
        if let Some(memory) = ctx.memory {
            if self.reserved_bytes > 0 {
                memory.release_raw(MOD_ENGINE_SUBSYSTEM_ID, self.reserved_bytes);
                self.reserved_bytes = 0;
            }
            let bytes = self.engine.diagnostics_snapshot().total_memory_bytes;
            if bytes > 0
                && memory
                    .try_reserve_raw(MOD_ENGINE_SUBSYSTEM_ID, bytes)
                    .is_ok()
            {
                self.reserved_bytes = bytes;
            }
        }
    }
}

impl Subsystem for ModEngineSubsystem {
    fn descriptor(&self) -> SubsystemDescriptor {
        SubsystemDescriptor {
            id: MOD_ENGINE_SUBSYSTEM_ID,
            dependencies: &[],
            update_priority: 28,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn init(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        if let Some(root) = self.engine.config.mods_root.clone() {
            if root.exists() {
                if let Err(err) = self.engine.discover_from_dir_isolated(&root) {
                    tracing::warn!(target: "hg_mod_engine", error = %err, "Mod discovery root rejected");
                    self.engine
                        .record_discovery_failure("mods_root".to_owned(), err.to_string());
                }
                if !self.engine.mods.is_empty() {
                    if let Err(err) = self.engine.resolve_all() {
                        self.refresh_budget(ctx);
                        self.sync_gauges(ctx);
                        return Err(EngineError::Failed {
                            message: err.to_string(),
                        });
                    }
                }
            }
        }
        self.refresh_budget(ctx);
        self.sync_gauges(ctx);
        Ok(())
    }

    fn start(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        let failures = self.engine.activate_all(None);
        for (mod_id, err) in &failures {
            tracing::warn!(
                target: "hg_mod_engine",
                mod_id = %mod_id,
                error = %err,
                "Mod failed activation and was isolated"
            );
        }
        let _ = self.engine.dispatch_event(&ModEvent::GameInitialized);
        self.refresh_budget(ctx);
        self.sync_gauges(ctx);
        Ok(())
    }

    fn fixed_update(&mut self, ctx: &mut SubsystemContext<'_>, _dt: Duration) -> EngineResult<()> {
        let _ = self.engine.step_tick(ctx.tick_index);
        self.refresh_budget(ctx);
        self.sync_gauges(ctx);
        Ok(())
    }

    fn shutdown(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.engine.shutdown_all(None);
        self.sync_gauges(ctx);
        if let Some(memory) = ctx.memory {
            if self.reserved_bytes > 0 {
                memory.release_raw(MOD_ENGINE_SUBSYSTEM_ID, self.reserved_bytes);
                self.reserved_bytes = 0;
            }
        }
        Ok(())
    }
}
