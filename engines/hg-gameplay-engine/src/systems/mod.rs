//! Deterministic gameplay system registry with topological ordering and cycle rejection.

use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::fmt;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::error::{GameplayError, GameplayResult};
use crate::rules::GameRulesRegistry;

/// Stable string-backed identifier for a registered gameplay system.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GameplaySystemId(String);

impl GameplaySystemId {
    /// Creates a validated system identifier (`[a-z0-9_.-]`, `2..=64` bytes).
    pub fn new(raw: &str) -> GameplayResult<Self> {
        if !(2..=64).contains(&raw.len())
            || !raw.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.' || b == b'-'
            })
        {
            return Err(GameplayError::InvalidConfig {
                field: "system_id",
                message: format!("invalid gameplay system id '{raw}'"),
            });
        }
        Ok(Self(raw.to_owned()))
    }

    /// Returns the string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for GameplaySystemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "GameplaySystemId({})", self.0)
    }
}

impl fmt::Display for GameplaySystemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Deterministic context passed into each gameplay system step (zero wall-clock dependence).
pub struct GameplaySystemContext<'a> {
    /// Monotonic simulation tick index.
    pub simulation_tick: u64,
    /// Fixed deterministic simulation timestep in seconds.
    pub fixed_dt_secs: f64,
    /// Read-only view of validated game rules.
    pub rules: &'a GameRulesRegistry,
}

/// Uniform trait implemented by gameplay systems orchestrated inside [`GameplaySystemRegistry`].
pub trait GameplaySystem: Send {
    /// Unique stable identity of this system.
    fn id(&self) -> GameplaySystemId;
    /// Explicit ordering priority (higher executes first among ready nodes).
    fn priority(&self) -> i32 {
        0
    }
    /// IDs of systems that must execute **before** this system.
    fn dependencies(&self) -> Vec<GameplaySystemId> {
        Vec::new()
    }
    /// Called once during gameplay initialization in topological order.
    fn init(&mut self, _ctx: &GameplaySystemContext<'_>) -> GameplayResult<()> {
        Ok(())
    }
    /// Called once per fixed simulation tick (bounded, deterministic).
    fn tick(&mut self, ctx: &GameplaySystemContext<'_>) -> GameplayResult<()>;
    /// Called once during orderly shutdown in reverse topological order.
    fn shutdown(&mut self) {}
}

struct SystemSlot {
    id: GameplaySystemId,
    priority: i32,
    dependencies: Vec<GameplaySystemId>,
    enabled: bool,
    system: Box<dyn GameplaySystem>,
    last_duration_us: u64,
    error_count: u64,
    last_error: Option<String>,
}

/// Redacted per-system diagnostic entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemDiagnosticEntry {
    /// System ID.
    pub id: GameplaySystemId,
    /// Whether the system is enabled.
    pub enabled: bool,
    /// Most recent tick duration in microseconds (best-effort OS timing).
    pub last_duration_us: u64,
    /// Total errors isolated for this system.
    pub error_count: u64,
    /// Optional last error summary.
    pub last_error: Option<String>,
}

/// Ordered registry resolving system execution order deterministically via Kahn's algorithm.
pub struct GameplaySystemRegistry {
    max_systems: usize,
    slots: BTreeMap<GameplaySystemId, SystemSlot>,
    exec_order: Vec<GameplaySystemId>,
    initialized: bool,
}

impl GameplaySystemRegistry {
    /// Creates an empty registry bounded by `max_systems`.
    pub fn new(max_systems: usize) -> Self {
        Self {
            max_systems: max_systems.max(1),
            slots: BTreeMap::new(),
            exec_order: Vec::new(),
            initialized: false,
        }
    }

    /// Registers a new system (rejects duplicates and capacity overflow).
    pub fn register<S: GameplaySystem + 'static>(&mut self, system: S) -> GameplayResult<()> {
        if self.slots.len() >= self.max_systems {
            return Err(GameplayError::InvalidConfig {
                field: "max_systems",
                message: format!(
                    "cannot exceed {} registered gameplay systems",
                    self.max_systems
                ),
            });
        }
        let id = system.id();
        if self.slots.contains_key(&id) {
            return Err(GameplayError::DuplicateSystem(id));
        }
        let priority = system.priority();
        let dependencies = system.dependencies();
        self.slots.insert(
            id.clone(),
            SystemSlot {
                id,
                priority,
                dependencies,
                enabled: true,
                system: Box::new(system),
                last_duration_us: 0,
                error_count: 0,
                last_error: None,
            },
        );
        self.exec_order.clear();
        Ok(())
    }

    /// Enables or disables a registered system without unregistering it.
    pub fn set_enabled(&mut self, id: &GameplaySystemId, enabled: bool) -> GameplayResult<()> {
        let slot = self
            .slots
            .get_mut(id)
            .ok_or_else(|| GameplayError::SystemNotFound(id.clone()))?;
        slot.enabled = enabled;
        Ok(())
    }

    /// Resolves deterministic topological execution order using priority tie-breaking.
    pub fn resolve_order(&mut self) -> GameplayResult<Vec<GameplaySystemId>> {
        let mut indegree: BTreeMap<GameplaySystemId, usize> = BTreeMap::new();
        let mut dependents: BTreeMap<GameplaySystemId, Vec<GameplaySystemId>> = BTreeMap::new();
        for id in self.slots.keys() {
            indegree.insert(id.clone(), 0);
            dependents.insert(id.clone(), Vec::new());
        }
        for (id, slot) in &self.slots {
            let mut unique_deps = BTreeSet::new();
            for dep in &slot.dependencies {
                if !self.slots.contains_key(dep) {
                    return Err(GameplayError::MissingSystemDependency {
                        system: id.clone(),
                        dependency: dep.clone(),
                    });
                }
                if unique_deps.insert(dep.clone()) {
                    *indegree.entry(id.clone()).or_insert(0) += 1;
                    dependents.entry(dep.clone()).or_default().push(id.clone());
                }
            }
        }

        // Max-heap keyed by (priority, Reverse(id)) so higher priority runs first, then lex ID.
        let mut ready: BinaryHeap<(i32, std::cmp::Reverse<GameplaySystemId>)> = BinaryHeap::new();
        for (id, &deg) in &indegree {
            if deg == 0 {
                ready.push((self.slots[id].priority, std::cmp::Reverse(id.clone())));
            }
        }

        let mut order = Vec::with_capacity(self.slots.len());
        while let Some((_, std::cmp::Reverse(id))) = ready.pop() {
            order.push(id.clone());
            if let Some(children) = dependents.get(&id) {
                for child in children {
                    if let Some(deg) = indegree.get_mut(child) {
                        *deg -= 1;
                        if *deg == 0 {
                            ready.push((
                                self.slots[child].priority,
                                std::cmp::Reverse(child.clone()),
                            ));
                        }
                    }
                }
            }
        }

        if order.len() != self.slots.len() {
            let remaining: Vec<GameplaySystemId> = indegree
                .into_iter()
                .filter_map(|(id, deg)| (deg > 0).then_some(id))
                .collect();
            return Err(GameplayError::SystemDependencyCycle(remaining));
        }

        self.exec_order = order.clone();
        Ok(order)
    }

    /// Resolves execution order and initializes all systems deterministically.
    pub fn init_all(&mut self, ctx: &GameplaySystemContext<'_>) -> GameplayResult<()> {
        if self.exec_order.is_empty() && !self.slots.is_empty() {
            self.resolve_order()?;
        }
        let order = self.exec_order.clone();
        for id in &order {
            if let Some(slot) = self.slots.get_mut(id) {
                if let Err(err) = slot.system.init(ctx) {
                    slot.error_count = slot.error_count.saturating_add(1);
                    slot.last_error = Some(err.to_string());
                    // Roll back previously initialized systems in reverse order.
                    let done: Vec<&GameplaySystemId> =
                        order.iter().take_while(|p| *p != id).collect();
                    for prev_id in done.into_iter().rev() {
                        if let Some(prev) = self.slots.get_mut(prev_id) {
                            prev.system.shutdown();
                        }
                    }
                    return Err(err);
                }
            }
        }
        self.initialized = true;
        Ok(())
    }

    /// Executes all enabled systems in deterministic order, isolating errors per system.
    ///
    /// Returns `(systems_run, isolated_errors)`.
    pub fn tick_all(
        &mut self,
        ctx: &GameplaySystemContext<'_>,
    ) -> (usize, Vec<(GameplaySystemId, String)>) {
        let mut run = 0usize;
        let mut errors = Vec::new();
        for id in &self.exec_order {
            let Some(slot) = self.slots.get_mut(id) else {
                continue;
            };
            if !slot.enabled {
                continue;
            }
            let start = Instant::now();
            match slot.system.tick(ctx) {
                Ok(()) => {}
                Err(err) => {
                    let msg = err.to_string();
                    slot.error_count = slot.error_count.saturating_add(1);
                    slot.last_error = Some(msg.clone());
                    errors.push((slot.id.clone(), msg));
                }
            }
            slot.last_duration_us = start.elapsed().as_micros() as u64;
            run += 1;
        }
        (run, errors)
    }

    /// Shuts down all systems in **reverse** deterministic execution order.
    pub fn shutdown_all(&mut self) {
        if self.exec_order.is_empty() {
            let ids: Vec<GameplaySystemId> = self.slots.keys().rev().cloned().collect();
            for id in ids {
                if let Some(slot) = self.slots.get_mut(&id) {
                    slot.system.shutdown();
                }
            }
        } else {
            for id in self.exec_order.iter().rev() {
                if let Some(slot) = self.slots.get_mut(id) {
                    slot.system.shutdown();
                }
            }
        }
        self.initialized = false;
    }

    /// Resolved execution order.
    pub fn exec_order(&self) -> &[GameplaySystemId] {
        &self.exec_order
    }

    /// Total registered systems.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Returns `true` if empty.
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Enabled system count.
    pub fn active_count(&self) -> usize {
        self.slots.values().filter(|s| s.enabled).count()
    }

    /// Redacted diagnostic entries in deterministic execution order.
    pub fn diagnostics(&self) -> Vec<SystemDiagnosticEntry> {
        self.slots
            .values()
            .map(|s| SystemDiagnosticEntry {
                id: s.id.clone(),
                enabled: s.enabled,
                last_duration_us: s.last_duration_us,
                error_count: s.error_count,
                last_error: s.last_error.clone(),
            })
            .collect()
    }
}
