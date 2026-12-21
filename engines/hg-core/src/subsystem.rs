//! Deterministic subsystem registry and dependency orchestration.
//!
//! Implements the design in `docs/architecture/phase-2/SUBSYSTEM_REGISTRY.md`:
//! - Static [`SubsystemId`] identifiers with duplicate `SubsystemId` and `TypeId` rejection.
//! - Self-dependency, missing-dependency, and circular-dependency detection.
//! - Deterministic Kahn topological sort ordered by `Reverse((update_priority, id.as_str()))`.
//! - Exact forward-order `init` / `start` / update / `resume` and reverse-order `pause` / `shutdown`.
//! - Safe partial-failure unwind clearing `has_initialized` / `has_started` flags so no
//!   subsystem is ever shut down twice.
//!
//! Note: `SubsystemId` intentionally omits `serde::Deserialize` because `&'static str`
//! cannot be safely deserialized from arbitrary owned JSON strings without leaking memory;
//! serialized diagnostic snapshots store owned `String` names.

use std::any::{Any, TypeId};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Duration;

use serde::Serialize;

use crate::diagnostics::EngineDiagnostics;
use crate::error::{EngineError, EngineResult};
use crate::events::EventBus;
use crate::memory::MemoryBudgetManager;
use crate::worker_pool::WorkerPool;

/// Stable human-readable identifier for an engine subsystem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct SubsystemId(&'static str);

impl SubsystemId {
    /// Creates a new subsystem identifier from a static string name.
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }

    /// Returns the static string name of this subsystem.
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for SubsystemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// Static registration metadata declared by a [`Subsystem`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubsystemDescriptor {
    /// Unique identifier for the subsystem.
    pub id: SubsystemId,
    /// Identifiers of subsystems that must initialize and start before this one.
    pub dependencies: &'static [SubsystemId],
    /// Deterministic tie-breaker among independent subsystems (lower runs first).
    pub update_priority: i32,
}

/// Explicit borrowed execution context passed to subsystem lifecycle and update hooks.
///
/// Services are `Some(...)` when invoked by [`Engine`](crate::Engine) and `None` in
/// minimal standalone unit tests constructed via [`Self::new`].
pub struct SubsystemContext<'a> {
    /// Current fixed-timestep simulation tick index.
    pub tick_index: u64,
    /// Current frame index.
    pub frame_index: u64,
    /// Typed bounded event bus for publishing/subscribing without globals.
    pub events: Option<&'a EventBus>,
    /// Bounded multi-threaded CPU worker pool.
    pub workers: Option<&'a WorkerPool>,
    /// Explicit per-subsystem logical memory budget manager.
    pub memory: Option<&'a MemoryBudgetManager>,
    /// Engine-owned diagnostics collector and `hg_performance::Registry`.
    pub diagnostics: Option<&'a mut EngineDiagnostics>,
}

impl<'a> SubsystemContext<'a> {
    /// Creates a minimal context carrying only tick and frame indices.
    pub fn new(tick_index: u64, frame_index: u64) -> Self {
        Self {
            tick_index,
            frame_index,
            events: None,
            workers: None,
            memory: None,
            diagnostics: None,
        }
    }

    /// Creates a full context borrowing all core engine services cleanly.
    pub fn with_services(
        tick_index: u64,
        frame_index: u64,
        events: &'a EventBus,
        workers: &'a WorkerPool,
        memory: &'a MemoryBudgetManager,
        diagnostics: &'a mut EngineDiagnostics,
    ) -> Self {
        Self {
            tick_index,
            frame_index,
            events: Some(events),
            workers: Some(workers),
            memory: Some(memory),
            diagnostics: Some(diagnostics),
        }
    }
}

impl Default for SubsystemContext<'_> {
    fn default() -> Self {
        Self::new(0, 0)
    }
}

/// Modular engine component managed by [`SubsystemRegistry`].
pub trait Subsystem: Send + 'static {
    /// Returns the subsystem's static descriptor (ID, dependencies, update priority).
    fn descriptor(&self) -> SubsystemDescriptor;

    /// Returns a type-erased immutable reference for safe dynamic downcasting.
    fn as_any(&self) -> &dyn Any;

    /// Returns a type-erased mutable reference for safe dynamic downcasting.
    fn as_any_mut(&mut self) -> &mut dyn Any;

    /// Initializes the subsystem after all declared dependencies have initialized.
    fn init(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        Ok(())
    }

    /// Starts the subsystem after all declared dependencies have started.
    fn start(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        Ok(())
    }

    /// Executes one deterministic fixed-timestep update.
    fn fixed_update(&mut self, _ctx: &mut SubsystemContext<'_>, _dt: Duration) -> EngineResult<()> {
        Ok(())
    }

    /// Executes one variable-rate frame update with interpolation factor `alpha` in `[0.0, 1.0)`.
    fn frame_update(&mut self, _ctx: &mut SubsystemContext<'_>, _alpha: f64) -> EngineResult<()> {
        Ok(())
    }

    /// Pauses the subsystem (called in reverse dependency order).
    fn pause(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        Ok(())
    }

    /// Resumes the subsystem (called in forward dependency order).
    fn resume(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        Ok(())
    }

    /// Shuts down the subsystem (called in reverse initialization order).
    fn shutdown(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        Ok(())
    }
}

struct RegisteredSubsystem {
    id: SubsystemId,
    type_id: TypeId,
    descriptor: SubsystemDescriptor,
    instance: Box<dyn Subsystem>,
    has_initialized: bool,
    has_started: bool,
}

/// Manages subsystem registration, dependency validation, topological ordering,
/// safe dynamic lookup, and deterministic lifecycle orchestration.
#[derive(Default)]
pub struct SubsystemRegistry {
    entries: Vec<RegisteredSubsystem>,
    by_type: HashMap<TypeId, usize>,
    by_id: HashMap<SubsystemId, usize>,
    resolved_order: Vec<SubsystemId>,
    resolved: bool,
    init_complete: bool,
    start_complete: bool,
}

impl SubsystemRegistry {
    /// Creates an empty subsystem registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the number of registered subsystems.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if no subsystems are registered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns `true` if dependency resolution has succeeded.
    pub fn is_resolved(&self) -> bool {
        self.resolved
    }

    /// Returns `true` if `init_all` completed successfully and has not been shut down.
    pub fn is_initialized(&self) -> bool {
        self.init_complete
    }

    /// Returns `true` if `start_all` completed successfully and has not been shut down.
    pub fn is_started(&self) -> bool {
        self.start_complete
    }

    /// Returns the resolved topological order (empty before [`Self::resolve_order`]).
    pub fn order(&self) -> &[SubsystemId] {
        &self.resolved_order
    }

    /// Returns `true` if a subsystem with the given identifier is registered.
    pub fn is_registered(&self, id: SubsystemId) -> bool {
        self.by_id.contains_key(&id)
    }

    /// Registers a concrete subsystem before resolution or initialization.
    ///
    /// Rejects duplicate [`SubsystemId`] values and duplicate Rust [`TypeId`]s.
    pub fn register<S: Subsystem>(&mut self, subsystem: S) -> EngineResult<()> {
        let descriptor = subsystem.descriptor();
        let id = descriptor.id;
        if self.resolved || self.init_complete || self.start_complete {
            return Err(EngineError::RegistryLocked {
                id,
                reason: "already resolved or initialized",
            });
        }
        let type_id = TypeId::of::<S>();
        if self.by_id.contains_key(&id) || self.by_type.contains_key(&type_id) {
            return Err(EngineError::DuplicateSubsystem { id });
        }

        let index = self.entries.len();
        self.entries.push(RegisteredSubsystem {
            id,
            type_id,
            descriptor,
            instance: Box::new(subsystem),
            has_initialized: false,
            has_started: false,
        });
        self.by_id.insert(id, index);
        self.by_type.insert(type_id, index);
        Ok(())
    }

    /// Validates all declared dependencies and computes a deterministic topological order.
    ///
    /// Reorders internal storage into initialization order so subsequent lifecycle and
    /// update passes scan a contiguous slice. Calling `resolve_order` again after it has
    /// succeeded returns the cached slice immediately.
    pub fn resolve_order(&mut self) -> EngineResult<&[SubsystemId]> {
        if self.resolved {
            return Ok(&self.resolved_order);
        }

        let count = self.entries.len();
        let mut in_degree = vec![0usize; count];
        let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); count];

        for (idx, entry) in self.entries.iter().enumerate() {
            let mut seen_deps: HashSet<SubsystemId> = HashSet::new();
            for &dep in entry.descriptor.dependencies {
                if dep == entry.id {
                    return Err(EngineError::SelfDependency {
                        subsystem: entry.id,
                    });
                }
                let Some(&dep_idx) = self.by_id.get(&dep) else {
                    return Err(EngineError::MissingDependency {
                        subsystem: entry.id,
                        dependency: dep,
                    });
                };
                if seen_deps.insert(dep) {
                    dependents[dep_idx].push(idx);
                    in_degree[idx] += 1;
                }
            }
        }

        // Rust's BinaryHeap is a max-heap; wrapping (priority, id) in Reverse ensures
        // lower update_priority and ascending lexicographical SubsystemId pop first.
        let mut ready: BinaryHeap<Reverse<(i32, &'static str, usize)>> = BinaryHeap::new();
        for (idx, &deg) in in_degree.iter().enumerate() {
            if deg == 0 {
                let entry = &self.entries[idx];
                ready.push(Reverse((
                    entry.descriptor.update_priority,
                    entry.id.as_str(),
                    idx,
                )));
            }
        }

        let mut order_indices = Vec::with_capacity(count);
        while let Some(Reverse((_, _, idx))) = ready.pop() {
            order_indices.push(idx);
            for &child in &dependents[idx] {
                in_degree[child] -= 1;
                if in_degree[child] == 0 {
                    let entry = &self.entries[child];
                    ready.push(Reverse((
                        entry.descriptor.update_priority,
                        entry.id.as_str(),
                        child,
                    )));
                }
            }
        }

        if order_indices.len() < count {
            let cycle = self.extract_cycle(&in_degree, &dependents);
            return Err(EngineError::CyclicDependency { cycle });
        }

        // Reorder entries into resolved topological order and rebuild lookup maps.
        let mut slots: Vec<Option<RegisteredSubsystem>> =
            self.entries.drain(..).map(Some).collect();
        self.entries = order_indices
            .into_iter()
            .filter_map(|orig_idx| slots[orig_idx].take())
            .collect();

        self.by_id.clear();
        self.by_type.clear();
        self.resolved_order.clear();
        for (new_idx, entry) in self.entries.iter().enumerate() {
            self.by_id.insert(entry.id, new_idx);
            self.by_type.insert(entry.type_id, new_idx);
            self.resolved_order.push(entry.id);
        }
        self.resolved = true;

        Ok(&self.resolved_order)
    }

    /// Returns an immutable reference to a registered subsystem by concrete type.
    pub fn get<S: Subsystem>(&self) -> Option<&S> {
        let &idx = self.by_type.get(&TypeId::of::<S>())?;
        self.entries[idx].instance.as_any().downcast_ref::<S>()
    }

    /// Returns a mutable reference to a registered subsystem by concrete type.
    pub fn get_mut<S: Subsystem>(&mut self) -> Option<&mut S> {
        let &idx = self.by_type.get(&TypeId::of::<S>())?;
        self.entries[idx].instance.as_any_mut().downcast_mut::<S>()
    }

    /// Returns an immutable trait-object reference by identifier.
    pub fn get_by_id(&self, id: SubsystemId) -> Option<&dyn Subsystem> {
        let &idx = self.by_id.get(&id)?;
        Some(self.entries[idx].instance.as_ref())
    }

    /// Returns a mutable trait-object reference by identifier.
    pub fn get_by_id_mut(&mut self, id: SubsystemId) -> Option<&mut dyn Subsystem> {
        let &idx = self.by_id.get(&id)?;
        Some(self.entries[idx].instance.as_mut())
    }

    /// Resolves dependencies if needed and initializes all subsystems in forward order.
    ///
    /// If subsystem `k` fails or panics during `init()`, already-initialized subsystems
    /// `0..k` are shut down in exact reverse order and their flags are cleared.
    /// Calling `init_all` again after success is an idempotent no-op returning `Ok(())`.
    pub fn init_all(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        if self.init_complete {
            return Ok(());
        }
        self.resolve_order()?;

        let count = self.entries.len();
        for idx in 0..count {
            let id = self.entries[idx].id;
            let result = catch_unwind(AssertUnwindSafe(|| self.entries[idx].instance.init(ctx)));
            match result {
                Ok(Ok(())) => {
                    self.entries[idx].has_initialized = true;
                }
                Ok(Err(err)) => {
                    let cleanup_errors = self.unwind_reverse(idx, ctx);
                    return Err(EngineError::SubsystemInitFailed {
                        subsystem: id,
                        message: err.to_string(),
                        cleanup_errors,
                    });
                }
                Err(payload) => {
                    let cleanup_errors = self.unwind_reverse(idx, ctx);
                    return Err(EngineError::SubsystemInitFailed {
                        subsystem: id,
                        message: format!("init panicked: {}", panic_message(payload.as_ref())),
                        cleanup_errors,
                    });
                }
            }
        }

        self.init_complete = true;
        Ok(())
    }

    /// Starts all initialized subsystems in forward topological order.
    ///
    /// If subsystem `k` fails or panics during `start()`, all initialized/started
    /// subsystems are unwound in exact reverse order and their flags are cleared so
    /// subsequent `shutdown_all` calls never double-shut-down any subsystem.
    pub fn start_all(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        if !self.init_complete {
            return Err(EngineError::Failed {
                message: "cannot start subsystems before init_all completes".to_owned(),
            });
        }
        if self.start_complete {
            return Ok(());
        }

        let count = self.entries.len();
        for idx in 0..count {
            let id = self.entries[idx].id;
            let result = catch_unwind(AssertUnwindSafe(|| self.entries[idx].instance.start(ctx)));
            match result {
                Ok(Ok(())) => {
                    self.entries[idx].has_started = true;
                }
                Ok(Err(err)) => {
                    let cleanup_errors = self.unwind_reverse(count, ctx);
                    self.init_complete = false;
                    self.start_complete = false;
                    return Err(EngineError::SubsystemStartFailed {
                        subsystem: id,
                        message: err.to_string(),
                        cleanup_errors,
                    });
                }
                Err(payload) => {
                    let cleanup_errors = self.unwind_reverse(count, ctx);
                    self.init_complete = false;
                    self.start_complete = false;
                    return Err(EngineError::SubsystemStartFailed {
                        subsystem: id,
                        message: format!("start panicked: {}", panic_message(payload.as_ref())),
                        cleanup_errors,
                    });
                }
            }
        }

        self.start_complete = true;
        Ok(())
    }

    /// Runs `fixed_update` on all started subsystems in forward topological order.
    pub fn fixed_update_all(
        &mut self,
        ctx: &mut SubsystemContext<'_>,
        dt: Duration,
    ) -> EngineResult<()> {
        self.fixed_update_all_timed(ctx, dt, |_, _, _| {})
    }

    /// Runs `fixed_update` on all started subsystems and reports per-subsystem durations (ms)
    /// while lending `ctx` back to the timing callback so `ctx.diagnostics` can be updated directly.
    pub fn fixed_update_all_timed<F>(
        &mut self,
        ctx: &mut SubsystemContext<'_>,
        dt: Duration,
        mut on_timing: F,
    ) -> EngineResult<()>
    where
        F: FnMut(&mut SubsystemContext<'_>, SubsystemId, f32),
    {
        for entry in &mut self.entries {
            if entry.has_started {
                let start = std::time::Instant::now();
                let res = entry.instance.fixed_update(ctx, dt);
                let ms = (start.elapsed().as_secs_f32() * 1000.0).max(0.000_1);
                on_timing(ctx, entry.id, ms);
                res?;
            }
        }
        Ok(())
    }

    /// Runs `frame_update` on all started subsystems in forward topological order.
    pub fn frame_update_all(
        &mut self,
        ctx: &mut SubsystemContext<'_>,
        alpha: f64,
    ) -> EngineResult<()> {
        self.frame_update_all_timed(ctx, alpha, |_, _, _| {})
    }

    /// Runs `frame_update` on all started subsystems and reports per-subsystem durations (ms)
    /// while lending `ctx` back to the timing callback so `ctx.diagnostics` can be updated directly.
    pub fn frame_update_all_timed<F>(
        &mut self,
        ctx: &mut SubsystemContext<'_>,
        alpha: f64,
        mut on_timing: F,
    ) -> EngineResult<()>
    where
        F: FnMut(&mut SubsystemContext<'_>, SubsystemId, f32),
    {
        for entry in &mut self.entries {
            if entry.has_started {
                let start = std::time::Instant::now();
                let res = entry.instance.frame_update(ctx, alpha);
                let ms = (start.elapsed().as_secs_f32() * 1000.0).max(0.000_1);
                on_timing(ctx, entry.id, ms);
                res?;
            }
        }
        Ok(())
    }

    /// Pauses all started subsystems in exact reverse topological order.
    pub fn pause_all(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        for entry in self.entries.iter_mut().rev() {
            if entry.has_started {
                entry.instance.pause(ctx)?;
            }
        }
        Ok(())
    }

    /// Resumes all started subsystems in exact forward topological order.
    pub fn resume_all(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        for entry in &mut self.entries {
            if entry.has_started {
                entry.instance.resume(ctx)?;
            }
        }
        Ok(())
    }

    /// Shuts down all initialized/started subsystems in exact reverse topological order.
    ///
    /// Safe to call repeatedly: subsystems whose flags are already cleared are skipped.
    /// Even if one subsystem returns an error or panics during shutdown, all remaining
    /// subsystems still shut down cleanly.
    pub fn shutdown_all(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        let count = self.entries.len();
        let errors = self.unwind_reverse(count, ctx);
        self.init_complete = false;
        self.start_complete = false;

        if errors.is_empty() {
            Ok(())
        } else {
            Err(EngineError::SubsystemShutdownFailed { errors })
        }
    }

    /// Unwinds entries in `0..up_to` in exact reverse order, clearing flags on each.
    fn unwind_reverse(&mut self, up_to: usize, ctx: &mut SubsystemContext<'_>) -> Vec<String> {
        let mut errors = Vec::new();
        for idx in (0..up_to).rev() {
            let entry = &mut self.entries[idx];
            if !entry.has_initialized && !entry.has_started {
                continue;
            }
            entry.has_started = false;
            entry.has_initialized = false;
            let id = entry.id;
            let result = catch_unwind(AssertUnwindSafe(|| entry.instance.shutdown(ctx)));
            match result {
                Ok(Ok(())) => {}
                Ok(Err(err)) => {
                    errors.push(format!("{id}: {err}"));
                }
                Err(payload) => {
                    errors.push(format!(
                        "{id}: shutdown panicked: {}",
                        panic_message(payload.as_ref())
                    ));
                }
            }
        }
        errors
    }

    /// Extracts a deterministic cycle path from nodes remaining with `in_degree > 0`.
    fn extract_cycle(&self, in_degree: &[usize], dependents: &[Vec<usize>]) -> Vec<SubsystemId> {
        // Build reverse adjacency over remaining nodes (node -> dependencies) for readable
        // A -> B -> A output matching declared dependency arrows.
        let mut remaining: Vec<usize> = in_degree
            .iter()
            .enumerate()
            .filter_map(|(idx, &deg)| (deg > 0).then_some(idx))
            .collect();
        remaining.sort_by_key(|&idx| self.entries[idx].id.as_str());

        let _ = dependents;
        let rem_set: HashSet<usize> = remaining.iter().copied().collect();
        let mut color = vec![0u8; self.entries.len()]; // 0=white, 1=gray, 2=black
        let mut stack: Vec<usize> = Vec::new();

        for start in remaining {
            if color[start] != 0 {
                continue;
            }
            if let Some(cycle) = self.dfs_cycle(start, &rem_set, &mut color, &mut stack) {
                return cycle;
            }
        }
        Vec::new()
    }

    fn dfs_cycle(
        &self,
        node: usize,
        rem_set: &HashSet<usize>,
        color: &mut [u8],
        stack: &mut Vec<usize>,
    ) -> Option<Vec<SubsystemId>> {
        color[node] = 1;
        stack.push(node);

        let mut deps: Vec<usize> = self.entries[node]
            .descriptor
            .dependencies
            .iter()
            .filter_map(|dep| self.by_id.get(dep).copied())
            .filter(|dep_idx| rem_set.contains(dep_idx))
            .collect();
        deps.sort_by_key(|&idx| self.entries[idx].id.as_str());

        for dep in deps {
            if color[dep] == 1 {
                if let Some(pos) = stack.iter().position(|&n| n == dep) {
                    let mut cycle: Vec<SubsystemId> =
                        stack[pos..].iter().map(|&i| self.entries[i].id).collect();
                    cycle.push(self.entries[dep].id);
                    return Some(cycle);
                }
            } else if color[dep] == 0 {
                if let Some(cycle) = self.dfs_cycle(dep, rem_set, color, stack) {
                    return Some(cycle);
                }
            }
        }

        stack.pop();
        color[node] = 2;
        None
    }
}

fn panic_message(payload: &(dyn Any + Send)) -> &str {
    if let Some(s) = payload.downcast_ref::<&str>() {
        s
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.as_str()
    } else {
        "unknown panic payload"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    type Log = Arc<Mutex<Vec<String>>>;

    fn record(log: &Log, entry: impl Into<String>) {
        log.lock().unwrap().push(entry.into());
    }

    macro_rules! dummy_subsystem {
        ($name:ident, $id:expr, $deps:expr, $prio:expr) => {
            struct $name {
                log: Log,
                fail_init: bool,
                fail_start: bool,
                fail_shutdown: bool,
                panic_init: bool,
                panic_shutdown: bool,
                counter: u32,
            }

            impl $name {
                fn new(log: Log) -> Self {
                    Self {
                        log,
                        fail_init: false,
                        fail_start: false,
                        fail_shutdown: false,
                        panic_init: false,
                        panic_shutdown: false,
                        counter: 0,
                    }
                }
            }

            impl Subsystem for $name {
                fn descriptor(&self) -> SubsystemDescriptor {
                    SubsystemDescriptor {
                        id: SubsystemId::new($id),
                        dependencies: $deps,
                        update_priority: $prio,
                    }
                }
                fn as_any(&self) -> &dyn Any {
                    self
                }
                fn as_any_mut(&mut self) -> &mut dyn Any {
                    self
                }
                fn init(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
                    if self.panic_init {
                        panic!("init boom");
                    }
                    if self.fail_init {
                        return Err(EngineError::Failed {
                            message: format!("{} init failed", $id),
                        });
                    }
                    record(&self.log, format!("init:{}", $id));
                    Ok(())
                }
                fn start(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
                    if self.fail_start {
                        return Err(EngineError::Failed {
                            message: format!("{} start failed", $id),
                        });
                    }
                    record(&self.log, format!("start:{}", $id));
                    Ok(())
                }
                fn fixed_update(
                    &mut self,
                    _ctx: &mut SubsystemContext<'_>,
                    _dt: Duration,
                ) -> EngineResult<()> {
                    self.counter += 1;
                    record(&self.log, format!("fixed:{}", $id));
                    Ok(())
                }
                fn frame_update(
                    &mut self,
                    _ctx: &mut SubsystemContext<'_>,
                    _alpha: f64,
                ) -> EngineResult<()> {
                    record(&self.log, format!("frame:{}", $id));
                    Ok(())
                }
                fn pause(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
                    record(&self.log, format!("pause:{}", $id));
                    Ok(())
                }
                fn resume(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
                    record(&self.log, format!("resume:{}", $id));
                    Ok(())
                }
                fn shutdown(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
                    record(&self.log, format!("shutdown:{}", $id));
                    if self.panic_shutdown {
                        panic!("shutdown boom");
                    }
                    if self.fail_shutdown {
                        return Err(EngineError::Failed {
                            message: format!("{} shutdown failed", $id),
                        });
                    }
                    Ok(())
                }
            }
        };
    }

    const ID_A: SubsystemId = SubsystemId::new("alpha");
    const ID_B: SubsystemId = SubsystemId::new("beta");
    const ID_C: SubsystemId = SubsystemId::new("gamma");
    const ID_Z: SubsystemId = SubsystemId::new("zeta");

    dummy_subsystem!(SubA, "alpha", &[], 10);
    dummy_subsystem!(SubB, "beta", &[ID_A], 10);
    dummy_subsystem!(SubC, "gamma", &[ID_B], 5);
    dummy_subsystem!(SubZ, "zeta", &[], 10);
    dummy_subsystem!(SubEarly, "early", &[], 1);
    const ID_SELF: SubsystemId = SubsystemId::new("self_dep");
    const ID_GHOST: SubsystemId = SubsystemId::new("ghost");
    dummy_subsystem!(SubSelf, "self_dep", &[ID_SELF], 0);
    dummy_subsystem!(SubMissing, "orphan", &[ID_GHOST], 0);

    // 3-node cycle: c1 -> c2 -> c3 -> c1
    const C1: SubsystemId = SubsystemId::new("c1");
    const C2: SubsystemId = SubsystemId::new("c2");
    const C3: SubsystemId = SubsystemId::new("c3");
    dummy_subsystem!(Cyc1, "c1", &[C2], 0);
    dummy_subsystem!(Cyc2, "c2", &[C3], 0);
    dummy_subsystem!(Cyc3, "c3", &[C1], 0);

    #[test]
    fn rejects_duplicate_id_and_duplicate_type() {
        let log = Log::default();
        let mut reg = SubsystemRegistry::new();
        reg.register(SubA::new(log.clone())).unwrap();

        // Duplicate type + ID.
        assert_eq!(
            reg.register(SubA::new(log.clone())),
            Err(EngineError::DuplicateSubsystem { id: ID_A })
        );

        // Distinct type sharing the same SubsystemId.
        struct AliasA;
        impl Subsystem for AliasA {
            fn descriptor(&self) -> SubsystemDescriptor {
                SubsystemDescriptor {
                    id: ID_A,
                    dependencies: &[],
                    update_priority: 0,
                }
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }
        }
        assert_eq!(
            reg.register(AliasA),
            Err(EngineError::DuplicateSubsystem { id: ID_A })
        );
    }

    #[test]
    fn detects_self_and_missing_dependencies() {
        let log = Log::default();
        let mut self_reg = SubsystemRegistry::new();
        self_reg.register(SubSelf::new(log.clone())).unwrap();
        assert_eq!(
            self_reg.resolve_order(),
            Err(EngineError::SelfDependency {
                subsystem: SubsystemId::new("self_dep"),
            })
        );

        let mut missing_reg = SubsystemRegistry::new();
        missing_reg.register(SubMissing::new(log)).unwrap();
        assert_eq!(
            missing_reg.resolve_order(),
            Err(EngineError::MissingDependency {
                subsystem: SubsystemId::new("orphan"),
                dependency: SubsystemId::new("ghost"),
            })
        );
    }

    #[test]
    fn detects_circular_dependency_with_cycle_path() {
        let log = Log::default();
        let mut reg = SubsystemRegistry::new();
        reg.register(Cyc1::new(log.clone())).unwrap();
        reg.register(Cyc2::new(log.clone())).unwrap();
        reg.register(Cyc3::new(log)).unwrap();

        let err = reg.resolve_order().unwrap_err();
        match err {
            EngineError::CyclicDependency { cycle } => {
                assert!(cycle.len() >= 4, "expected 3-node cycle closed: {cycle:?}");
                assert_eq!(cycle.first(), cycle.last());
                assert!(cycle.contains(&C1));
                assert!(cycle.contains(&C2));
                assert!(cycle.contains(&C3));
            }
            other => panic!("expected CyclicDependency, got {other:?}"),
        }
    }

    #[test]
    fn deterministic_topological_and_priority_tie_break_order() {
        let log = Log::default();
        let mut reg = SubsystemRegistry::new();
        // Deliberately register out of order.
        reg.register(SubC::new(log.clone())).unwrap();
        reg.register(SubZ::new(log.clone())).unwrap();
        reg.register(SubB::new(log.clone())).unwrap();
        reg.register(SubA::new(log.clone())).unwrap();
        reg.register(SubEarly::new(log)).unwrap();

        let order: Vec<&str> = reg
            .resolve_order()
            .unwrap()
            .iter()
            .map(|id| id.as_str())
            .collect();
        // Priority 1 ("early") first; then priority 10 ascending ("alpha", "zeta");
        // once "alpha" resolves, "beta" (prio 10) becomes ready and sorts before "zeta";
        // once "beta" resolves, "gamma" (prio 5) pops before "zeta" (prio 10).
        assert_eq!(order, vec!["early", "alpha", "beta", "gamma", "zeta"]);

        // Cannot register once resolved.
        assert!(matches!(
            reg.register(SubMissing::new(Log::default())),
            Err(EngineError::RegistryLocked { .. })
        ));
    }

    #[test]
    fn init_start_update_pause_resume_and_reverse_shutdown() {
        let log = Log::default();
        let mut reg = SubsystemRegistry::new();
        reg.register(SubC::new(log.clone())).unwrap();
        reg.register(SubB::new(log.clone())).unwrap();
        reg.register(SubA::new(log.clone())).unwrap();

        let mut ctx = SubsystemContext::new(1, 2);
        reg.init_all(&mut ctx).unwrap();
        reg.start_all(&mut ctx).unwrap();
        reg.fixed_update_all(&mut ctx, Duration::from_millis(16))
            .unwrap();
        reg.frame_update_all(&mut ctx, 0.5).unwrap();
        reg.pause_all(&mut ctx).unwrap();
        reg.resume_all(&mut ctx).unwrap();
        reg.shutdown_all(&mut ctx).unwrap();
        // Repeated shutdown is a safe no-op.
        reg.shutdown_all(&mut ctx).unwrap();

        let recorded = log.lock().unwrap().clone();
        assert_eq!(
            recorded,
            vec![
                "init:alpha",
                "init:beta",
                "init:gamma",
                "start:alpha",
                "start:beta",
                "start:gamma",
                "fixed:alpha",
                "fixed:beta",
                "fixed:gamma",
                "frame:alpha",
                "frame:beta",
                "frame:gamma",
                "pause:gamma",
                "pause:beta",
                "pause:alpha",
                "resume:alpha",
                "resume:beta",
                "resume:gamma",
                "shutdown:gamma",
                "shutdown:beta",
                "shutdown:alpha",
            ]
        );
    }

    #[test]
    fn partial_init_failure_unwinds_only_initialized_in_reverse_order() {
        let log = Log::default();
        let mut reg = SubsystemRegistry::new();
        reg.register(SubA::new(log.clone())).unwrap();
        reg.register(SubB::new(log.clone())).unwrap();
        let mut failing_c = SubC::new(log.clone());
        failing_c.fail_init = true;
        reg.register(failing_c).unwrap();

        let mut ctx = SubsystemContext::default();
        let err = reg.init_all(&mut ctx).unwrap_err();
        assert!(matches!(
            err,
            EngineError::SubsystemInitFailed {
                subsystem,
                ref cleanup_errors,
                ..
            } if subsystem == ID_C && cleanup_errors.is_empty()
        ));
        assert!(!reg.is_initialized());

        // Subsequent shutdown does NOT double-shut-down anything.
        reg.shutdown_all(&mut ctx).unwrap();

        let recorded = log.lock().unwrap().clone();
        assert_eq!(
            recorded,
            vec!["init:alpha", "init:beta", "shutdown:beta", "shutdown:alpha"]
        );
    }

    #[test]
    fn partial_init_panic_unwinds_and_captures_cleanup_errors() {
        let log = Log::default();
        let mut reg = SubsystemRegistry::new();
        let mut sub_a = SubA::new(log.clone());
        sub_a.fail_shutdown = true;
        reg.register(sub_a).unwrap();
        let mut sub_b = SubB::new(log.clone());
        sub_b.panic_init = true;
        reg.register(sub_b).unwrap();

        let mut ctx = SubsystemContext::default();
        let err = reg.init_all(&mut ctx).unwrap_err();
        match err {
            EngineError::SubsystemInitFailed {
                subsystem,
                message,
                cleanup_errors,
            } => {
                assert_eq!(subsystem, ID_B);
                assert!(message.contains("init boom"));
                assert_eq!(cleanup_errors.len(), 1);
                assert!(cleanup_errors[0].contains("alpha"));
            }
            other => panic!("expected SubsystemInitFailed, got {other:?}"),
        }
    }

    #[test]
    fn partial_start_failure_unwinds_all_initialized_subsystems() {
        let log = Log::default();
        let mut reg = SubsystemRegistry::new();
        reg.register(SubA::new(log.clone())).unwrap();
        let mut sub_b = SubB::new(log.clone());
        sub_b.fail_start = true;
        reg.register(sub_b).unwrap();
        reg.register(SubC::new(log.clone())).unwrap();

        let mut ctx = SubsystemContext::default();
        reg.init_all(&mut ctx).unwrap();
        let err = reg.start_all(&mut ctx).unwrap_err();
        assert!(matches!(
            err,
            EngineError::SubsystemStartFailed { subsystem, .. } if subsystem == ID_B
        ));
        assert!(!reg.is_initialized());
        assert!(!reg.is_started());

        // Safe no-op after unwind.
        reg.shutdown_all(&mut ctx).unwrap();

        let recorded = log.lock().unwrap().clone();
        assert_eq!(
            recorded,
            vec![
                "init:alpha",
                "init:beta",
                "init:gamma",
                "start:alpha",
                "shutdown:gamma",
                "shutdown:beta",
                "shutdown:alpha",
            ]
        );
    }

    #[test]
    fn shutdown_continues_past_errors_and_panics() {
        let log = Log::default();
        let mut reg = SubsystemRegistry::new();
        reg.register(SubA::new(log.clone())).unwrap();
        let mut sub_b = SubB::new(log.clone());
        sub_b.panic_shutdown = true;
        reg.register(sub_b).unwrap();
        let mut sub_c = SubC::new(log.clone());
        sub_c.fail_shutdown = true;
        reg.register(sub_c).unwrap();

        let mut ctx = SubsystemContext::default();
        reg.init_all(&mut ctx).unwrap();
        let err = reg.shutdown_all(&mut ctx).unwrap_err();
        match err {
            EngineError::SubsystemShutdownFailed { errors } => {
                assert_eq!(errors.len(), 2);
                assert!(errors[0].contains("gamma"));
                assert!(errors[1].contains("beta"));
            }
            other => panic!("expected SubsystemShutdownFailed, got {other:?}"),
        }

        let recorded = log.lock().unwrap().clone();
        assert!(recorded.contains(&"shutdown:alpha".to_owned()));
        assert!(recorded.contains(&"shutdown:beta".to_owned()));
        assert!(recorded.contains(&"shutdown:gamma".to_owned()));
    }

    #[test]
    fn typed_and_dynamic_lookup_works_safely() {
        let log = Log::default();
        let mut reg = SubsystemRegistry::new();
        reg.register(SubA::new(log.clone())).unwrap();
        reg.register(SubB::new(log)).unwrap();
        reg.resolve_order().unwrap();

        assert!(reg.is_registered(ID_A));
        assert!(!reg.is_registered(ID_Z));
        assert!(reg.get::<SubC>().is_none());

        reg.get_mut::<SubA>().unwrap().counter = 42;
        assert_eq!(reg.get::<SubA>().unwrap().counter, 42);
        assert_eq!(reg.get_by_id(ID_B).unwrap().descriptor().id, ID_B);
        assert_eq!(reg.get_by_id_mut(ID_B).unwrap().descriptor().id, ID_B);
    }
}
