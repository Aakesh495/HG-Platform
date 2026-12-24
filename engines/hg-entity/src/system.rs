//! Deterministic sequential system registration, topological ordering, and execution metrics.

use std::any::TypeId;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::fmt;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::diagnostics::EntitySystemTimingSnapshot;
use crate::error::{EntityError, EntityResult};
use crate::world::EntityWorld;

/// Static identifier for an HG Entity System.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct EntitySystemId(&'static str);

impl EntitySystemId {
    /// Creates a new static system identifier.
    pub const fn new(id: &'static str) -> Self {
        Self(id)
    }

    /// Returns the string slice of this identifier.
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for EntitySystemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// Configuration for a registered [`EntitySystem`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntitySystemConfig {
    /// Whether this system executes during ticks.
    pub enabled: bool,
    /// Lower numeric priority runs earlier when dependencies allow.
    pub priority: i32,
}

impl Default for EntitySystemConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            priority: 0,
        }
    }
}

/// Component read/write access declaration used by [`EntityScheduler::parallel_batches`]
/// to group conflict-free systems into safe deterministic execution waves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemAccess {
    /// Component types read immutably by this system.
    pub reads: HashSet<TypeId>,
    /// Component types mutated exclusively by this system.
    pub writes: HashSet<TypeId>,
    /// If `true`, the system requires exclusive world access (conflicts with every other system).
    pub exclusive_world: bool,
}

impl SystemAccess {
    /// Conservative default requiring exclusive world access.
    pub fn exclusive() -> Self {
        Self {
            reads: HashSet::new(),
            writes: HashSet::new(),
            exclusive_world: true,
        }
    }

    /// Creates a non-exclusive access set ready for explicit `read::<T>()` / `write::<T>()` declarations.
    pub fn empty() -> Self {
        Self {
            reads: HashSet::new(),
            writes: HashSet::new(),
            exclusive_world: false,
        }
    }

    /// Declares an immutable read of component `T`.
    pub fn read<T: 'static>(mut self) -> Self {
        self.reads.insert(TypeId::of::<T>());
        self
    }

    /// Declares an exclusive mutable write of component `T`.
    pub fn write<T: 'static>(mut self) -> Self {
        self.writes.insert(TypeId::of::<T>());
        self
    }

    /// Returns `true` if `self` and `other` have any write-write or read-write conflict.
    pub fn conflicts_with(&self, other: &Self) -> bool {
        if self.exclusive_world || other.exclusive_world {
            return true;
        }
        self.writes
            .iter()
            .any(|t| other.writes.contains(t) || other.reads.contains(t))
            || other.writes.iter().any(|t| self.reads.contains(t))
    }
}

/// Modular system executed deterministically against an [`EntityWorld`].
///
/// Systems that override [`Self::access`] with disjoint read/write sets can be grouped into
/// safe parallel execution waves via [`EntityScheduler::parallel_batches`].
pub trait EntitySystem: Send + 'static {
    /// Unique identifier for this system.
    fn id(&self) -> EntitySystemId;

    /// Other system IDs that must run before this system.
    fn dependencies(&self) -> &'static [EntitySystemId] {
        &[]
    }

    /// Component read/write access declaration (defaults to conservative [`SystemAccess::exclusive`]).
    fn access(&self) -> SystemAccess {
        SystemAccess::exclusive()
    }

    /// Default scheduling configuration.
    fn default_config(&self) -> EntitySystemConfig {
        EntitySystemConfig::default()
    }

    /// Called once when the scheduler initializes.
    fn init(&mut self, _world: &mut EntityWorld) -> EntityResult<()> {
        Ok(())
    }

    /// Executes one deterministic simulation tick.
    fn run(&mut self, world: &mut EntityWorld, dt_secs: f32) -> EntityResult<()>;

    /// Called during reverse-order scheduler shutdown.
    fn shutdown(&mut self, _world: &mut EntityWorld) -> EntityResult<()> {
        Ok(())
    }
}

struct RegisteredSystem {
    id: EntitySystemId,
    config: EntitySystemConfig,
    system: Box<dyn EntitySystem>,
    initialized: bool,
    run_count: u64,
    last_duration_us: u64,
    max_duration_us: u64,
}

/// Deterministic sequential scheduler managing [`EntitySystem`] lifecycle and execution.
#[derive(Default)]
pub struct EntityScheduler {
    systems: Vec<RegisteredSystem>,
    index_by_id: HashMap<EntitySystemId, usize>,
    execution_order: Vec<usize>,
    last_tick_us: u64,
}

impl EntityScheduler {
    /// Creates an empty scheduler.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a system, rejecting duplicate IDs and self-dependencies.
    pub fn register<S: EntitySystem>(&mut self, system: S) -> EntityResult<()> {
        self.register_with_config(system.default_config(), system)
    }

    /// Registers a system with an explicit [`EntitySystemConfig`].
    pub fn register_with_config<S: EntitySystem>(
        &mut self,
        config: EntitySystemConfig,
        system: S,
    ) -> EntityResult<()> {
        let id = system.id();
        if self.index_by_id.contains_key(&id) {
            return Err(EntityError::DuplicateSystem(id));
        }
        if system.dependencies().contains(&id) {
            return Err(EntityError::SelfSystemDependency(id));
        }
        let idx = self.systems.len();
        self.index_by_id.insert(id, idx);
        self.systems.push(RegisteredSystem {
            id,
            config,
            system: Box::new(system),
            initialized: false,
            run_count: 0,
            last_duration_us: 0,
            max_duration_us: 0,
        });
        self.execution_order.clear();
        Ok(())
    }

    /// Enables or disables a registered system without unregistering it.
    pub fn set_enabled(&mut self, id: EntitySystemId, enabled: bool) -> EntityResult<()> {
        let idx = *self
            .index_by_id
            .get(&id)
            .ok_or(EntityError::SystemNotFound(id))?;
        self.systems[idx].config.enabled = enabled;
        Ok(())
    }

    /// Returns whether a registered system is currently enabled.
    pub fn is_enabled(&self, id: EntitySystemId) -> EntityResult<bool> {
        let idx = *self
            .index_by_id
            .get(&id)
            .ok_or(EntityError::SystemNotFound(id))?;
        Ok(self.systems[idx].config.enabled)
    }

    /// Resolves deterministic topological execution order using Kahn's algorithm with
    /// `(priority, id)` tie-breaking. Detects missing and circular dependencies.
    pub fn resolve_order(&mut self) -> EntityResult<Vec<EntitySystemId>> {
        let n = self.systems.len();
        let mut indegree = vec![0usize; n];
        let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); n];

        for (i, reg) in self.systems.iter().enumerate() {
            for &dep in reg.system.dependencies() {
                let Some(&dep_idx) = self.index_by_id.get(&dep) else {
                    return Err(EntityError::MissingSystemDependency {
                        system: reg.id,
                        dependency: dep,
                    });
                };
                indegree[i] += 1;
                dependents[dep_idx].push(i);
            }
        }

        let mut heap: BinaryHeap<Reverse<(i32, &'static str, usize)>> = BinaryHeap::new();
        for (i, &deg) in indegree.iter().enumerate() {
            if deg == 0 {
                heap.push(Reverse((
                    self.systems[i].config.priority,
                    self.systems[i].id.as_str(),
                    i,
                )));
            }
        }

        let mut order = Vec::with_capacity(n);
        while let Some(Reverse((_, _, idx))) = heap.pop() {
            order.push(idx);
            for &next in &dependents[idx] {
                indegree[next] -= 1;
                if indegree[next] == 0 {
                    heap.push(Reverse((
                        self.systems[next].config.priority,
                        self.systems[next].id.as_str(),
                        next,
                    )));
                }
            }
        }

        if order.len() != n {
            let cycle = self.find_cycle_description();
            return Err(EntityError::CircularSystemDependency(cycle));
        }

        let ids = order.iter().map(|&i| self.systems[i].id).collect();
        self.execution_order = order;
        Ok(ids)
    }

    /// Initializes all systems in deterministic topological order, unwinding initialized
    /// systems in reverse order if any initialization fails.
    pub fn init_all(&mut self, world: &mut EntityWorld) -> EntityResult<()> {
        if self.execution_order.len() != self.systems.len() {
            self.resolve_order()?;
        }
        let order = self.execution_order.clone();
        let mut init_done: Vec<usize> = Vec::new();
        for idx in order {
            let sys_id = self.systems[idx].id;
            if let Err(err) = self.systems[idx].system.init(world) {
                for done_idx in init_done.into_iter().rev() {
                    let _ = self.systems[done_idx].system.shutdown(world);
                    self.systems[done_idx].initialized = false;
                }
                return Err(EntityError::SystemFailed {
                    system: sys_id,
                    phase: "init",
                    message: err.to_string(),
                });
            }
            self.systems[idx].initialized = true;
            init_done.push(idx);
        }
        Ok(())
    }

    /// Runs all enabled systems sequentially in deterministic order, then flushes pending
    /// entity destructions cleanly. Stops immediately on the first system error.
    pub fn run_tick(&mut self, world: &mut EntityWorld, dt_secs: f32) -> EntityResult<usize> {
        if self.execution_order.len() != self.systems.len() {
            self.resolve_order()?;
        }
        let tick_start = Instant::now();
        let order = self.execution_order.clone();
        let mut executed = 0usize;

        for idx in order {
            if !self.systems[idx].config.enabled {
                continue;
            }
            let sys_id = self.systems[idx].id;
            let sys_start = Instant::now();
            if let Err(err) = self.systems[idx].system.run(world, dt_secs) {
                return Err(EntityError::SystemFailed {
                    system: sys_id,
                    phase: "run",
                    message: err.to_string(),
                });
            }
            let us = sys_start.elapsed().as_micros() as u64;
            let reg = &mut self.systems[idx];
            reg.run_count = reg.run_count.saturating_add(1);
            reg.last_duration_us = us;
            if us > reg.max_duration_us {
                reg.max_duration_us = us;
            }
            executed += 1;
        }
        let _ = world.flush_pending_destroys()?;
        self.last_tick_us = tick_start.elapsed().as_micros() as u64;
        Ok(executed)
    }

    /// Shuts down all initialized systems in reverse topological order, collecting any errors.
    pub fn shutdown_all(&mut self, world: &mut EntityWorld) -> Vec<EntityError> {
        let mut errors = Vec::new();
        let order: Vec<usize> = if self.execution_order.len() == self.systems.len() {
            self.execution_order.iter().copied().rev().collect()
        } else {
            (0..self.systems.len()).rev().collect()
        };
        for idx in order {
            if !self.systems[idx].initialized {
                continue;
            }
            let sys_id = self.systems[idx].id;
            if let Err(err) = self.systems[idx].system.shutdown(world) {
                errors.push(EntityError::SystemFailed {
                    system: sys_id,
                    phase: "shutdown",
                    message: err.to_string(),
                });
            }
            self.systems[idx].initialized = false;
        }
        errors
    }

    /// Returns the number of registered systems.
    pub fn len(&self) -> usize {
        self.systems.len()
    }

    /// Returns `true` if no systems are registered.
    pub fn is_empty(&self) -> bool {
        self.systems.is_empty()
    }

    /// Returns the most recent full tick duration in microseconds.
    pub const fn last_tick_us(&self) -> u64 {
        self.last_tick_us
    }

    /// Computes deterministic, conflict-free execution waves honoring both explicit system
    /// dependencies and [`SystemAccess`] read/write conflicts. Systems in the same batch share
    /// no conflicting component writes and may safely execute in parallel on future workers.
    pub fn parallel_batches(&mut self) -> EntityResult<Vec<Vec<EntitySystemId>>> {
        if self.execution_order.len() != self.systems.len() {
            self.resolve_order()?;
        }
        let accesses: Vec<SystemAccess> = self.systems.iter().map(|s| s.system.access()).collect();
        let mut batches: Vec<Vec<usize>> = Vec::new();
        let mut batch_of: HashMap<EntitySystemId, usize> = HashMap::new();

        for &sys_idx in &self.execution_order {
            if !self.systems[sys_idx].config.enabled {
                continue;
            }
            let mut min_batch = 0usize;
            for dep in self.systems[sys_idx].system.dependencies() {
                if let Some(&b) = batch_of.get(dep) {
                    min_batch = min_batch.max(b + 1);
                }
            }
            let sys_access = &accesses[sys_idx];
            let mut placed = None;
            for (b_idx, batch) in batches.iter_mut().enumerate().skip(min_batch) {
                let conflict = batch
                    .iter()
                    .any(|&other| sys_access.conflicts_with(&accesses[other]));
                if !conflict {
                    batch.push(sys_idx);
                    placed = Some(b_idx);
                    break;
                }
            }
            let final_batch = if let Some(b_idx) = placed {
                b_idx
            } else {
                while batches.len() < min_batch {
                    batches.push(Vec::new());
                }
                batches.push(vec![sys_idx]);
                batches.len() - 1
            };
            batch_of.insert(self.systems[sys_idx].id, final_batch);
        }

        Ok(batches
            .into_iter()
            .filter(|b| !b.is_empty())
            .map(|b| b.into_iter().map(|i| self.systems[i].id).collect())
            .collect())
    }

    /// Exports structured per-system timing snapshots.
    pub fn timing_snapshots(&self) -> Vec<EntitySystemTimingSnapshot> {
        self.systems
            .iter()
            .map(|r| EntitySystemTimingSnapshot {
                system_id: r.id.as_str().to_owned(),
                enabled: r.config.enabled,
                run_count: r.run_count,
                last_duration_us: r.last_duration_us,
                max_duration_us: r.max_duration_us,
            })
            .collect()
    }

    fn find_cycle_description(&self) -> String {
        let mut adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for reg in &self.systems {
            adj.insert(
                reg.id.as_str(),
                reg.system
                    .dependencies()
                    .iter()
                    .map(|d| d.as_str())
                    .collect(),
            );
        }
        let mut visited = HashSet::new();
        let mut on_stack = Vec::new();
        for &start in adj.keys() {
            if let Some(cycle) = dfs_cycle(start, &adj, &mut visited, &mut on_stack) {
                return cycle;
            }
        }
        "unknown cycle".to_owned()
    }
}

fn dfs_cycle<'a>(
    node: &'a str,
    adj: &BTreeMap<&'a str, Vec<&'a str>>,
    visited: &mut HashSet<&'a str>,
    stack: &mut Vec<&'a str>,
) -> Option<String> {
    if let Some(pos) = stack.iter().position(|&s| s == node) {
        let mut path: Vec<&str> = stack[pos..].to_vec();
        path.push(node);
        return Some(path.join(" -> "));
    }
    if !visited.insert(node) {
        return None;
    }
    stack.push(node);
    if let Some(deps) = adj.get(node) {
        for &dep in deps {
            if let Some(found) = dfs_cycle(dep, adj, visited, stack) {
                return Some(found);
            }
        }
    }
    stack.pop();
    None
}
