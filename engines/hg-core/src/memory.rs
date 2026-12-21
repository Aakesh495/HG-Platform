//! Explicit per-subsystem logical memory budget accounting and enforcement.
//!
//! Implements the design in `docs/architecture/phase-2/MEMORY_BUDGET.md`:
//! - Race-free atomic CAS reservation loops (`compare_exchange_weak`) with overflow
//!   protection (`checked_add`) so concurrent threads can never overshoot hard caps.
//! - Global hard-cap failure atomically rolls back the subsystem reservation.
//! - `peak_bytes` is updated via `fetch_max` **strictly after** both CAS checks succeed.
//! - Zero-byte reservations succeed as safe no-ops; unregistered subsystems fail explicitly.
//! - RAII [`OwnedBudgetToken`] releases its exact byte count at most once on drop.
//! - Optional [`EventBus`] attachment publishes bounded [`BudgetEvent`] notifications
//!   after releasing internal locks.
//! - Implements [`ResourceBudget`] so [`ResourceStore`](crate::ResourceStore) reserves
//!   and releases directly against this manager.
//!
//! ## Scope Honesty Note
//! This module tracks **engine-managed logical allocations** registered explicitly by
//! subsystems and resource stores. It does not override `#[global_allocator]` or measure
//! total OS process RSS/private bytes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use hg_performance::{Counter, Gauge, Registry};
use serde::{Deserialize, Serialize};

use crate::error::{EngineError, EngineResult};
use crate::events::EventBus;
use crate::resources::ResourceBudget;
use crate::subsystem::SubsystemId;

/// Default engine-tracked global hard limit (512 MiB).
pub const DEFAULT_GLOBAL_HARD_LIMIT_BYTES: u64 = 512 * 1024 * 1024;
/// Default global soft warning ratio (85%).
pub const DEFAULT_GLOBAL_SOFT_RATIO: f32 = 0.85;

/// Per-subsystem soft and hard logical byte limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsystemBudgetLimit {
    /// Warning threshold in bytes (must be `<= hard_limit_bytes`).
    pub soft_limit_bytes: u64,
    /// Strict ceiling in bytes (must be `<= global_hard_limit_bytes`).
    pub hard_limit_bytes: u64,
}

/// Configuration for [`MemoryBudgetManager`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetConfig {
    /// Global engine-tracked memory ceiling across all subsystems (bytes, `> 0`).
    pub global_hard_limit_bytes: u64,
    /// Global warning threshold ratio (finite, `0.0 < ratio <= 1.0`).
    pub global_soft_ratio: f32,
    /// Optional per-subsystem budget overrides keyed by subsystem name.
    pub subsystems: HashMap<String, SubsystemBudgetLimit>,
}

impl Default for BudgetConfig {
    fn default() -> Self {
        Self {
            global_hard_limit_bytes: DEFAULT_GLOBAL_HARD_LIMIT_BYTES,
            global_soft_ratio: DEFAULT_GLOBAL_SOFT_RATIO,
            subsystems: HashMap::new(),
        }
    }
}

impl BudgetConfig {
    /// Validates global and per-subsystem budget bounds.
    pub fn validate(&self) -> EngineResult<()> {
        if self.global_hard_limit_bytes == 0 {
            return Err(EngineError::InvalidBudgetConfig {
                message: "global_hard_limit_bytes must be greater than 0".to_owned(),
            });
        }
        if !self.global_soft_ratio.is_finite()
            || self.global_soft_ratio <= 0.0
            || self.global_soft_ratio > 1.0
        {
            return Err(EngineError::InvalidBudgetConfig {
                message: format!(
                    "global_soft_ratio {} must be finite and within (0.0, 1.0]",
                    self.global_soft_ratio
                ),
            });
        }
        for (name, limit) in &self.subsystems {
            if limit.soft_limit_bytes > limit.hard_limit_bytes {
                return Err(EngineError::InvalidBudgetConfig {
                    message: format!(
                        "subsystem '{name}' soft_limit_bytes ({}) exceeds hard_limit_bytes ({})",
                        limit.soft_limit_bytes, limit.hard_limit_bytes
                    ),
                });
            }
            if limit.hard_limit_bytes > self.global_hard_limit_bytes {
                return Err(EngineError::InvalidBudgetConfig {
                    message: format!(
                        "subsystem '{name}' hard_limit_bytes ({}) exceeds global_hard_limit_bytes ({})",
                        limit.hard_limit_bytes, self.global_hard_limit_bytes
                    ),
                });
            }
        }
        Ok(())
    }

    /// Computes the derived global soft limit in bytes.
    pub fn global_soft_limit_bytes(&self) -> u64 {
        let raw = (self.global_hard_limit_bytes as f64) * f64::from(self.global_soft_ratio);
        if raw.is_finite() && raw >= 0.0 {
            (raw.round() as u64).min(self.global_hard_limit_bytes)
        } else {
            self.global_hard_limit_bytes
        }
    }
}

/// Kind of budget notification published to [`EventBus`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BudgetEventKind {
    /// A successful reservation put subsystem or global usage above its soft threshold.
    SoftLimitReached,
    /// A reservation was denied because it would exceed a hard limit.
    HardLimitExceeded,
}

/// Notification event published when a budget soft or hard threshold is crossed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetEvent {
    /// Subsystem name associated with the event.
    pub subsystem: String,
    /// Threshold kind.
    pub kind: BudgetEventKind,
    /// Bytes requested by the reservation.
    pub requested_bytes: u64,
    /// Usage in bytes at the time of the event.
    pub used_bytes: u64,
    /// Limit in bytes that was reached or exceeded.
    pub limit_bytes: u64,
}

/// Per-subsystem usage snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsystemBudgetReport {
    /// Subsystem name.
    pub subsystem: String,
    /// Current reserved logical bytes.
    pub used_bytes: u64,
    /// Monotonic peak reserved logical bytes.
    pub peak_bytes: u64,
    /// Soft warning threshold in bytes.
    pub soft_limit_bytes: u64,
    /// Hard ceiling in bytes.
    pub hard_limit_bytes: u64,
    /// Cumulative successful non-zero reservations.
    pub reservations: u64,
    /// Cumulative hard-limit rejections.
    pub violations: u64,
    /// Whether current usage exceeds `soft_limit_bytes`.
    pub over_soft_limit: bool,
}

/// Global and per-subsystem logical memory accounting snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryBudgetReport {
    /// Total engine-tracked logical bytes currently reserved across all subsystems.
    pub global_used_bytes: u64,
    /// Monotonic global peak engine-tracked logical bytes.
    pub global_peak_bytes: u64,
    /// Configured global hard limit in bytes.
    pub global_hard_limit_bytes: u64,
    /// Derived global soft warning threshold in bytes.
    pub global_soft_limit_bytes: u64,
    /// Cumulative hard-limit rejections across all subsystems.
    pub total_violations: u64,
    /// Per-subsystem usage reports sorted deterministically by name.
    pub subsystems: Vec<SubsystemBudgetReport>,
}

struct SubsystemAccounting {
    name: String,
    soft_limit_bytes: u64,
    hard_limit_bytes: u64,
    used_bytes: AtomicU64,
    peak_bytes: AtomicU64,
    reservations: AtomicU64,
    violations: AtomicU64,
    used_gauge: Gauge,
}

struct InnerState {
    global_hard_limit_bytes: u64,
    global_soft_limit_bytes: u64,
    global_used_bytes: AtomicU64,
    global_peak_bytes: AtomicU64,
    total_violations: AtomicU64,
    subsystems: RwLock<HashMap<String, Arc<SubsystemAccounting>>>,
    events: RwLock<Option<Arc<EventBus>>>,
    metrics_lock: Mutex<RegistryHandles>,
}

struct RegistryHandles {
    global_used: Gauge,
    global_peak: Gauge,
    violations: Counter,
}

/// Thread-safe logical memory budget manager backed by atomic CAS accounting.
///
/// Cloning [`MemoryBudgetManager`] is not needed; use [`Arc<MemoryBudgetManager>`]
/// when sharing across subsystems and [`OwnedBudgetToken`]s.
pub struct MemoryBudgetManager {
    inner: Arc<InnerState>,
    metrics: Arc<Mutex<Option<MetricRegistryRef>>>,
}

struct MetricRegistryRef {
    used_gauges: HashMap<String, Gauge>,
}

impl MemoryBudgetManager {
    /// Creates a new validated memory budget manager registered against `metrics`.
    pub fn new(config: BudgetConfig, metrics: &Registry) -> EngineResult<Self> {
        config.validate()?;
        let global_soft_limit_bytes = config.global_soft_limit_bytes();
        let handles = RegistryHandles {
            global_used: metrics.gauge_with_unit("hg.core.memory.global_used_bytes", &[], "bytes"),
            global_peak: metrics.gauge_with_unit("hg.core.memory.global_peak_bytes", &[], "bytes"),
            violations: metrics.counter("hg.core.memory.violations", &[]),
        };

        let mut subs = HashMap::new();
        let mut used_gauges = HashMap::new();
        for (name, limit) in config.subsystems {
            let gauge = metrics.gauge_with_unit(
                "hg.core.memory.subsystem_used_bytes",
                &[("subsystem", name.as_str())],
                "bytes",
            );
            used_gauges.insert(name.clone(), gauge.clone());
            subs.insert(
                name.clone(),
                Arc::new(SubsystemAccounting {
                    name,
                    soft_limit_bytes: limit.soft_limit_bytes,
                    hard_limit_bytes: limit.hard_limit_bytes,
                    used_bytes: AtomicU64::new(0),
                    peak_bytes: AtomicU64::new(0),
                    reservations: AtomicU64::new(0),
                    violations: AtomicU64::new(0),
                    used_gauge: gauge,
                }),
            );
        }

        Ok(Self {
            inner: Arc::new(InnerState {
                global_hard_limit_bytes: config.global_hard_limit_bytes,
                global_soft_limit_bytes,
                global_used_bytes: AtomicU64::new(0),
                global_peak_bytes: AtomicU64::new(0),
                total_violations: AtomicU64::new(0),
                subsystems: RwLock::new(subs),
                events: RwLock::new(None),
                metrics_lock: Mutex::new(handles),
            }),
            metrics: Arc::new(Mutex::new(Some(MetricRegistryRef { used_gauges }))),
        })
    }

    /// Attaches an [`EventBus`] for publishing bounded [`BudgetEvent`] notifications.
    pub fn attach_event_bus(&self, events: Arc<EventBus>) {
        let mut guard = self.inner.events.write().unwrap_or_else(|e| e.into_inner());
        *guard = Some(events);
    }

    /// Registers a subsystem budget limit (idempotently validates against global cap).
    pub fn register_subsystem(
        &self,
        id: SubsystemId,
        limit: SubsystemBudgetLimit,
    ) -> EngineResult<()> {
        self.register_subsystem_with_metrics(id, limit, None)
    }

    /// Registers a subsystem budget limit and binds its gauge onto `metrics` when provided.
    pub fn register_subsystem_with_metrics(
        &self,
        id: SubsystemId,
        limit: SubsystemBudgetLimit,
        metrics: Option<&Registry>,
    ) -> EngineResult<()> {
        if limit.soft_limit_bytes > limit.hard_limit_bytes {
            return Err(EngineError::InvalidBudgetConfig {
                message: format!(
                    "subsystem '{id}' soft_limit_bytes ({}) exceeds hard_limit_bytes ({})",
                    limit.soft_limit_bytes, limit.hard_limit_bytes
                ),
            });
        }
        if limit.hard_limit_bytes > self.inner.global_hard_limit_bytes {
            return Err(EngineError::InvalidBudgetConfig {
                message: format!(
                    "subsystem '{id}' hard_limit_bytes ({}) exceeds global_hard_limit_bytes ({})",
                    limit.hard_limit_bytes, self.inner.global_hard_limit_bytes
                ),
            });
        }

        let name = id.as_str().to_owned();
        let mut subs = self
            .inner
            .subsystems
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if subs.contains_key(&name) {
            return Err(EngineError::InvalidBudgetConfig {
                message: format!("subsystem '{id}' is already registered in memory budget"),
            });
        }

        let gauge = if let Some(reg) = metrics {
            reg.gauge_with_unit(
                "hg.core.memory.subsystem_used_bytes",
                &[("subsystem", id.as_str())],
                "bytes",
            )
        } else {
            // Standalone ephemeral gauge when no Registry reference is supplied at runtime.
            let local_reg = Registry::new();
            local_reg.gauge_with_unit(
                "hg.core.memory.subsystem_used_bytes",
                &[("subsystem", id.as_str())],
                "bytes",
            )
        };

        if let Some(ref mut mref) = *self.metrics.lock().unwrap_or_else(|e| e.into_inner()) {
            mref.used_gauges.insert(name.clone(), gauge.clone());
        }

        subs.insert(
            name.clone(),
            Arc::new(SubsystemAccounting {
                name,
                soft_limit_bytes: limit.soft_limit_bytes,
                hard_limit_bytes: limit.hard_limit_bytes,
                used_bytes: AtomicU64::new(0),
                peak_bytes: AtomicU64::new(0),
                reservations: AtomicU64::new(0),
                violations: AtomicU64::new(0),
                used_gauge: gauge,
            }),
        );
        Ok(())
    }

    /// Attempts to reserve `bytes` under `id` and returns an RAII [`OwnedBudgetToken`].
    pub fn try_reserve(&self, id: SubsystemId, bytes: u64) -> EngineResult<OwnedBudgetToken> {
        if bytes == 0 {
            return Ok(OwnedBudgetToken::empty());
        }
        let sub = self.try_reserve_inner(id, bytes)?;
        Ok(OwnedBudgetToken {
            inner: Some(Arc::clone(&self.inner)),
            subsystem: Some(sub),
            bytes,
            released: AtomicBool::new(false),
        })
    }

    /// Attempts to reserve `bytes` without returning a guard (paired with [`Self::release_raw`]).
    pub fn try_reserve_raw(&self, id: SubsystemId, bytes: u64) -> EngineResult<()> {
        if bytes == 0 {
            return Ok(());
        }
        let _ = self.try_reserve_inner(id, bytes)?;
        Ok(())
    }

    /// Releases `bytes` previously reserved via [`Self::try_reserve_raw`].
    pub fn release_raw(&self, id: SubsystemId, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let sub = {
            let subs = self
                .inner
                .subsystems
                .read()
                .unwrap_or_else(|e| e.into_inner());
            subs.get(id.as_str()).cloned()
        };
        if let Some(entry) = sub {
            release_accounting(&self.inner, &entry, bytes);
        }
    }

    /// Returns a deterministic snapshot of global and per-subsystem accounting.
    pub fn report(&self) -> MemoryBudgetReport {
        let mut subsystems: Vec<SubsystemBudgetReport> = {
            let subs = self
                .inner
                .subsystems
                .read()
                .unwrap_or_else(|e| e.into_inner());
            subs.values()
                .map(|s| {
                    let used = s.used_bytes.load(Ordering::Acquire);
                    SubsystemBudgetReport {
                        subsystem: s.name.clone(),
                        used_bytes: used,
                        peak_bytes: s.peak_bytes.load(Ordering::Relaxed),
                        soft_limit_bytes: s.soft_limit_bytes,
                        hard_limit_bytes: s.hard_limit_bytes,
                        reservations: s.reservations.load(Ordering::Relaxed),
                        violations: s.violations.load(Ordering::Relaxed),
                        over_soft_limit: used > s.soft_limit_bytes,
                    }
                })
                .collect()
        };
        subsystems.sort_by(|a, b| a.subsystem.cmp(&b.subsystem));

        MemoryBudgetReport {
            global_used_bytes: self.inner.global_used_bytes.load(Ordering::Acquire),
            global_peak_bytes: self.inner.global_peak_bytes.load(Ordering::Relaxed),
            global_hard_limit_bytes: self.inner.global_hard_limit_bytes,
            global_soft_limit_bytes: self.inner.global_soft_limit_bytes,
            total_violations: self.inner.total_violations.load(Ordering::Relaxed),
            subsystems,
        }
    }

    fn try_reserve_inner(
        &self,
        id: SubsystemId,
        bytes: u64,
    ) -> EngineResult<Arc<SubsystemAccounting>> {
        let sub = {
            let subs = self
                .inner
                .subsystems
                .read()
                .unwrap_or_else(|e| e.into_inner());
            subs.get(id.as_str()).cloned()
        }
        .ok_or(EngineError::UnknownBudgetSubsystem { subsystem: id })?;

        // Step 1: CAS-reserve against subsystem hard cap (with overflow protection).
        let sub_new = match cas_reserve(&sub.used_bytes, bytes, sub.hard_limit_bytes) {
            Ok(v) => v,
            Err(current) => {
                self.record_violation(&sub);
                self.emit_event(BudgetEvent {
                    subsystem: sub.name.clone(),
                    kind: BudgetEventKind::HardLimitExceeded,
                    requested_bytes: bytes,
                    used_bytes: current,
                    limit_bytes: sub.hard_limit_bytes,
                });
                return Err(EngineError::MemoryBudgetExceeded {
                    subsystem: id,
                    requested_bytes: bytes,
                    used_bytes: current,
                    limit_bytes: sub.hard_limit_bytes,
                });
            }
        };

        // Step 2: CAS-reserve against global hard cap; roll back subsystem on failure.
        let global_new = match cas_reserve(
            &self.inner.global_used_bytes,
            bytes,
            self.inner.global_hard_limit_bytes,
        ) {
            Ok(v) => v,
            Err(current_global) => {
                sub.used_bytes.fetch_sub(bytes, Ordering::AcqRel);
                self.record_violation(&sub);
                self.emit_event(BudgetEvent {
                    subsystem: sub.name.clone(),
                    kind: BudgetEventKind::HardLimitExceeded,
                    requested_bytes: bytes,
                    used_bytes: current_global,
                    limit_bytes: self.inner.global_hard_limit_bytes,
                });
                return Err(EngineError::MemoryBudgetExceeded {
                    subsystem: id,
                    requested_bytes: bytes,
                    used_bytes: current_global,
                    limit_bytes: self.inner.global_hard_limit_bytes,
                });
            }
        };

        // Step 3: Both checks succeeded — NOW update peaks, reservation counter, and gauges.
        sub.peak_bytes.fetch_max(sub_new, Ordering::Relaxed);
        sub.reservations.fetch_add(1, Ordering::Relaxed);
        sub.used_gauge.set(sub_new as f64);

        let global_peak = self
            .inner
            .global_peak_bytes
            .fetch_max(global_new, Ordering::Relaxed)
            .max(global_new);

        {
            let handles = self
                .inner
                .metrics_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            handles.global_used.set(global_new as f64);
            handles.global_peak.set(global_peak as f64);
        }

        // Step 4: Publish soft-limit warning outside internal locks.
        if sub_new > sub.soft_limit_bytes {
            self.emit_event(BudgetEvent {
                subsystem: sub.name.clone(),
                kind: BudgetEventKind::SoftLimitReached,
                requested_bytes: bytes,
                used_bytes: sub_new,
                limit_bytes: sub.soft_limit_bytes,
            });
        } else if global_new > self.inner.global_soft_limit_bytes {
            self.emit_event(BudgetEvent {
                subsystem: sub.name.clone(),
                kind: BudgetEventKind::SoftLimitReached,
                requested_bytes: bytes,
                used_bytes: global_new,
                limit_bytes: self.inner.global_soft_limit_bytes,
            });
        }

        Ok(sub)
    }

    fn record_violation(&self, sub: &SubsystemAccounting) {
        sub.violations.fetch_add(1, Ordering::Relaxed);
        self.inner.total_violations.fetch_add(1, Ordering::Relaxed);
        let handles = self
            .inner
            .metrics_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        handles.violations.add(1);
    }

    fn emit_event(&self, event: BudgetEvent) {
        let bus = {
            let guard = self.inner.events.read().unwrap_or_else(|e| e.into_inner());
            guard.clone()
        };
        if let Some(bus) = bus {
            // Bounded event bus drops/rejects cleanly without deadlocking the budget caller.
            let _ = bus.publish(event);
        }
    }
}

impl ResourceBudget for MemoryBudgetManager {
    fn try_reserve_bytes(&self, subsystem: SubsystemId, bytes: u64) -> EngineResult<()> {
        self.try_reserve_raw(subsystem, bytes)
    }

    fn release_bytes(&self, subsystem: SubsystemId, bytes: u64) {
        self.release_raw(subsystem, bytes);
    }
}

/// RAII token representing a live byte reservation inside [`MemoryBudgetManager`].
///
/// Dropping this token releases its reserved bytes exactly once.
pub struct OwnedBudgetToken {
    inner: Option<Arc<InnerState>>,
    subsystem: Option<Arc<SubsystemAccounting>>,
    bytes: u64,
    released: AtomicBool,
}

impl OwnedBudgetToken {
    fn empty() -> Self {
        Self {
            inner: None,
            subsystem: None,
            bytes: 0,
            released: AtomicBool::new(true),
        }
    }

    /// Returns the number of bytes held by this reservation.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Releases the reservation early (idempotent; subsequent drop is a no-op).
    pub fn release(&self) {
        if self
            .released
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            if let (Some(ref inner), Some(ref sub)) = (&self.inner, &self.subsystem) {
                release_accounting(inner, sub, self.bytes);
            }
        }
    }
}

impl Drop for OwnedBudgetToken {
    fn drop(&mut self) {
        self.release();
    }
}

fn cas_reserve(atomic: &AtomicU64, bytes: u64, hard_limit: u64) -> Result<u64, u64> {
    let mut current = atomic.load(Ordering::Acquire);
    loop {
        let Some(next) = current.checked_add(bytes) else {
            return Err(current);
        };
        if next > hard_limit {
            return Err(current);
        }
        match atomic.compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return Ok(next),
            Err(actual) => current = actual,
        }
    }
}

fn cas_release(atomic: &AtomicU64, bytes: u64) -> u64 {
    let mut current = atomic.load(Ordering::Acquire);
    loop {
        let next = current.saturating_sub(bytes);
        match atomic.compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return next,
            Err(actual) => current = actual,
        }
    }
}

fn release_accounting(inner: &InnerState, sub: &SubsystemAccounting, bytes: u64) {
    let sub_after = cas_release(&sub.used_bytes, bytes);
    sub.used_gauge.set(sub_after as f64);
    let global_after = cas_release(&inner.global_used_bytes, bytes);
    let handles = inner.metrics_lock.lock().unwrap_or_else(|e| e.into_inner());
    handles.global_used.set(global_after as f64);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::OverflowPolicy;
    use crate::resources::ResourceStore;
    use std::thread;

    const SUB_TEX: SubsystemId = SubsystemId::new("textures");
    const SUB_MESH: SubsystemId = SubsystemId::new("meshes");

    fn manager_with_limits(
        global: u64,
        tex_soft: u64,
        tex_hard: u64,
    ) -> (MemoryBudgetManager, Registry) {
        let reg = Registry::new();
        let cfg = BudgetConfig {
            global_hard_limit_bytes: global,
            global_soft_ratio: 0.8,
            subsystems: HashMap::new(),
        };
        let mgr = MemoryBudgetManager::new(cfg, &reg).unwrap();
        mgr.register_subsystem_with_metrics(
            SUB_TEX,
            SubsystemBudgetLimit {
                soft_limit_bytes: tex_soft,
                hard_limit_bytes: tex_hard,
            },
            Some(&reg),
        )
        .unwrap();
        (mgr, reg)
    }

    #[test]
    fn validates_budget_config_bounds() {
        let reg = Registry::new();
        assert!(MemoryBudgetManager::new(
            BudgetConfig {
                global_hard_limit_bytes: 0,
                ..BudgetConfig::default()
            },
            &reg
        )
        .is_err());

        for bad_ratio in [0.0, -0.1, 1.1, f32::NAN, f32::INFINITY] {
            assert!(MemoryBudgetManager::new(
                BudgetConfig {
                    global_soft_ratio: bad_ratio,
                    ..BudgetConfig::default()
                },
                &reg
            )
            .is_err());
        }

        let mut subs = HashMap::new();
        subs.insert(
            "bad".to_owned(),
            SubsystemBudgetLimit {
                soft_limit_bytes: 200,
                hard_limit_bytes: 100,
            },
        );
        assert!(MemoryBudgetManager::new(
            BudgetConfig {
                global_hard_limit_bytes: 500,
                global_soft_ratio: 0.8,
                subsystems: subs,
            },
            &reg
        )
        .is_err());
    }

    #[test]
    fn raii_token_releases_once_and_zero_bytes_is_noop() {
        let (mgr, reg) = manager_with_limits(1000, 500, 800);
        let zero = mgr.try_reserve(SUB_TEX, 0).unwrap();
        assert_eq!(zero.bytes(), 0);

        let token = mgr.try_reserve(SUB_TEX, 300).unwrap();
        assert_eq!(mgr.report().global_used_bytes, 300);
        assert_eq!(
            reg.gauge_with_unit("hg.core.memory.global_used_bytes", &[], "bytes")
                .get(),
            300.0
        );
        token.release();
        token.release(); // idempotent!
        drop(token);
        assert_eq!(mgr.report().global_used_bytes, 0);
        assert_eq!(mgr.report().global_peak_bytes, 300);
    }

    #[test]
    fn global_cap_failure_rolls_back_subsystem_without_inflating_peak() {
        let (mgr, _reg) = manager_with_limits(100, 90, 100);
        mgr.register_subsystem(
            SUB_MESH,
            SubsystemBudgetLimit {
                soft_limit_bytes: 90,
                hard_limit_bytes: 100,
            },
        )
        .unwrap();

        let _t1 = mgr.try_reserve(SUB_TEX, 70).unwrap();
        // MESH hard cap allows 50, but global cap (70 + 50 = 120 > 100) must reject and roll back!
        assert!(matches!(
            mgr.try_reserve(SUB_MESH, 50),
            Err(EngineError::MemoryBudgetExceeded { .. })
        ));

        let rep = mgr.report();
        assert_eq!(rep.global_used_bytes, 70);
        assert_eq!(rep.global_peak_bytes, 70);
        assert_eq!(rep.total_violations, 1);

        let mesh_rep = rep
            .subsystems
            .iter()
            .find(|s| s.subsystem == "meshes")
            .unwrap();
        assert_eq!(mesh_rep.used_bytes, 0);
        assert_eq!(mesh_rep.peak_bytes, 0);
        assert_eq!(mesh_rep.violations, 1);
    }

    #[test]
    fn emits_soft_and_hard_budget_events() {
        let (mgr, _reg) = manager_with_limits(1000, 50, 100);
        let bus = Arc::new(EventBus::new(16, OverflowPolicy::DropOldest));
        let reader = bus.subscribe::<BudgetEvent>();
        mgr.attach_event_bus(bus);

        let _t1 = mgr.try_reserve(SUB_TEX, 60).unwrap();
        let ev1 = reader.try_recv().unwrap();
        assert_eq!(ev1.kind, BudgetEventKind::SoftLimitReached);
        assert_eq!(ev1.used_bytes, 60);

        assert!(mgr.try_reserve(SUB_TEX, 50).is_err());
        let ev2 = reader.try_recv().unwrap();
        assert_eq!(ev2.kind, BudgetEventKind::HardLimitExceeded);
    }

    #[test]
    fn overflow_and_unknown_subsystem_rejected_safely() {
        let (mgr, _reg) = manager_with_limits(1000, 500, 1000);
        assert!(matches!(
            mgr.try_reserve(SubsystemId::new("ghost"), 10),
            Err(EngineError::UnknownBudgetSubsystem { .. })
        ));
        let _t = mgr.try_reserve(SUB_TEX, 10).unwrap();
        assert!(matches!(
            mgr.try_reserve(SUB_TEX, u64::MAX),
            Err(EngineError::MemoryBudgetExceeded { .. })
        ));
        assert_eq!(mgr.report().global_used_bytes, 10);
    }

    #[test]
    fn concurrent_reservations_never_overshoot_hard_cap() {
        let reg = Registry::new();
        let mgr = Arc::new(
            MemoryBudgetManager::new(
                BudgetConfig {
                    global_hard_limit_bytes: 100,
                    global_soft_ratio: 0.9,
                    subsystems: HashMap::new(),
                },
                &reg,
            )
            .unwrap(),
        );
        mgr.register_subsystem(
            SUB_TEX,
            SubsystemBudgetLimit {
                soft_limit_bytes: 90,
                hard_limit_bytes: 100,
            },
        )
        .unwrap();

        let handles: Vec<_> = (0..8)
            .map(|_| {
                let mgr = Arc::clone(&mgr);
                thread::spawn(move || {
                    for _ in 0..200 {
                        if let Ok(tok) = mgr.try_reserve(SUB_TEX, 25) {
                            assert!(mgr.report().global_used_bytes <= 100);
                            drop(tok);
                        }
                    }
                })
            })
            .collect();

        for h in handles {
            h.join().unwrap();
        }

        let rep = mgr.report();
        assert!(rep.global_peak_bytes <= 100);
        assert_eq!(rep.global_used_bytes, 0);
    }

    #[test]
    fn integrates_directly_with_resource_store() {
        let (mgr, _reg) = manager_with_limits(256, 128, 256);
        let mut store = ResourceStore::<Vec<u8>>::new(SUB_TEX, 8);
        let id = store
            .register(Some("sprite".into()), "texture", vec![0u8; 64], 64, 0, &mgr)
            .unwrap();
        assert_eq!(mgr.report().global_used_bytes, 64);

        store.remove(id, &mgr).unwrap();
        assert_eq!(mgr.report().global_used_bytes, 0);
    }
}
