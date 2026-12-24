//! Bounded, deterministic cooperative script scheduler with fairness and budget accounting.
//!
//! ## Guarantees vs. Best-Effort Behavior
//! - **Deterministic:** Queue ordering (`priority` + per-priority round-robin fairness + FIFO
//!   `enqueued_seq`), bounded queue capacity, task cancellation, per-tick fuel caps, and
//!   consecutive-failure policy transitions are strictly deterministic.
//! - **Best-effort:** Wall-clock duration accounting (`elapsed_us`) depends on OS scheduling and
//!   CPU frequency scaling; cooperative WASM fuel metering cannot preempt a blocking host call.

use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::error::{ScriptError, ScriptResult};
use crate::events::ScriptEvent;
use crate::script::{ScriptId, ScriptPriority};

/// Unique opaque handle for a scheduled script task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScriptTaskId(pub u64);

/// Policy applied when a script exceeds its execution budget or fails consecutively.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailurePolicy {
    /// Pause the script in `Suspended` until explicitly resumed or reloaded.
    #[default]
    Suspend,
    /// Temporarily skip the script for `cooldown_ticks`.
    Cooldown,
    /// Transition the script to terminal `Failed` state.
    Fail,
    /// Record the failure and isolate without suspending (still respects `max_fuel_per_tick`).
    Isolate,
}

/// Work item executed cooperatively by the scheduler.
#[derive(Debug, Clone)]
pub enum ScriptTaskKind {
    /// Periodic tick callback (`hg_script_on_tick`).
    Tick(u64),
    /// Event delivery callback (`hg_script_on_event`).
    Event(ScriptEvent),
    /// Host-approved deferred task requested by a script inside `hg_script_defer_task`.
    Deferred {
        /// Bounded tag identifier.
        tag: String,
        /// Bounded payload bytes/UTF-8 string.
        payload: String,
    },
    /// Optional exported zero-arg `i32` function name.
    ExportCall(String),
}

/// Queued task record owned by the scheduler.
#[derive(Debug, Clone)]
pub struct ScriptTask {
    /// Unique task handle.
    pub id: ScriptTaskId,
    /// Target script ID.
    pub script_id: ScriptId,
    /// Scheduling priority bucket.
    pub priority: ScriptPriority,
    /// Task payload.
    pub kind: ScriptTaskKind,
    /// Requested fuel cap (clamped against host `max_fuel_per_tick` and script cap).
    pub fuel_budget: u64,
    /// Monotonic enqueue sequence number for deterministic tie-breaking.
    pub enqueued_seq: u64,
}

/// Per-script execution accounting tracked by the scheduler.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptAccounting {
    /// Total tasks executed.
    pub tasks_executed: u64,
    /// Cumulative fuel spent.
    pub fuel_spent: u64,
    /// Cumulative wall-clock duration in microseconds (best-effort OS timing).
    pub total_duration_us: u64,
    /// Most recent task duration in microseconds.
    pub last_duration_us: u64,
    /// Total times this script exhausted its fuel budget.
    pub budget_exceeded_count: u64,
    /// Current consecutive failure streak (reset on success).
    pub consecutive_failures: u32,
    /// If non-zero and greater than current tick, script is in cooldown.
    pub cooldown_until_tick: u64,
}

/// Bounded scheduler with priority buckets, fairness rotation, and cancellation.
#[derive(Debug)]
pub struct ScriptScheduler {
    next_id: u64,
    next_seq: u64,
    queue_capacity: usize,
    max_tasks_per_tick: usize,
    max_fuel_per_tick: u64,
    max_consecutive_failures: u32,
    cooldown_ticks: u64,
    failure_policy: FailurePolicy,
    buckets: [VecDeque<ScriptTask>; 4],
    round_robin_cursor: usize,
    accounting: BTreeMap<ScriptId, ScriptAccounting>,
}

impl ScriptScheduler {
    /// Creates a bounded [`ScriptScheduler`].
    pub fn new(
        queue_capacity: usize,
        max_tasks_per_tick: usize,
        max_fuel_per_tick: u64,
        max_consecutive_failures: u32,
        cooldown_ticks: u64,
        failure_policy: FailurePolicy,
    ) -> Self {
        Self {
            next_id: 1,
            next_seq: 1,
            queue_capacity: queue_capacity.max(1),
            max_tasks_per_tick: max_tasks_per_tick.max(1),
            max_fuel_per_tick: max_fuel_per_tick.max(1),
            max_consecutive_failures: max_consecutive_failures.max(1),
            cooldown_ticks,
            failure_policy,
            buckets: [
                VecDeque::new(),
                VecDeque::new(),
                VecDeque::new(),
                VecDeque::new(),
            ],
            round_robin_cursor: 0,
            accounting: BTreeMap::new(),
        }
    }

    /// Total queued tasks across all priority buckets.
    pub fn queue_len(&self) -> usize {
        self.buckets.iter().map(VecDeque::len).sum()
    }

    /// Configured queue capacity.
    pub const fn queue_capacity(&self) -> usize {
        self.queue_capacity
    }

    /// Configured per-tick aggregate fuel limit.
    pub const fn max_fuel_per_tick(&self) -> u64 {
        self.max_fuel_per_tick
    }

    /// Configured maximum tasks drained per tick.
    pub const fn max_tasks_per_tick(&self) -> usize {
        self.max_tasks_per_tick
    }

    /// Configured failure policy.
    pub const fn failure_policy(&self) -> FailurePolicy {
        self.failure_policy
    }

    /// Enqueues a task onto its priority bucket, failing closed if the bounded queue is full.
    pub fn enqueue(
        &mut self,
        script_id: ScriptId,
        priority: ScriptPriority,
        kind: ScriptTaskKind,
        fuel_budget: u64,
    ) -> ScriptResult<ScriptTaskId> {
        if self.queue_len() >= self.queue_capacity {
            return Err(ScriptError::QueueFull {
                capacity: self.queue_capacity,
            });
        }
        let id = ScriptTaskId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        let enqueued_seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        let idx = priority as usize;
        self.buckets[idx].push_back(ScriptTask {
            id,
            script_id,
            priority,
            kind,
            fuel_budget: fuel_budget.min(self.max_fuel_per_tick),
            enqueued_seq,
        });
        Ok(id)
    }

    /// Cancels a specific queued task by handle. Returns `true` if removed.
    pub fn cancel_task(&mut self, id: ScriptTaskId) -> bool {
        for bucket in &mut self.buckets {
            if let Some(pos) = bucket.iter().position(|t| t.id == id) {
                bucket.remove(pos);
                return true;
            }
        }
        false
    }

    /// Cancels all pending tasks owned by `script_id` (used on suspend/unload/reload).
    pub fn cancel_script_tasks(&mut self, script_id: &ScriptId) -> usize {
        let mut removed = 0usize;
        for bucket in &mut self.buckets {
            let before = bucket.len();
            bucket.retain(|t| &t.script_id != script_id);
            removed += before - bucket.len();
        }
        removed
    }

    /// Pops the next task using weighted deterministic fairness across priority buckets
    /// so high-priority bursts cannot permanently starve lower-priority work.
    ///
    /// Pattern per 8-step cycle: `[Critical, High, Critical, Normal, High, Normal, Critical, Low]`,
    /// falling back to the highest non-empty bucket if the scheduled bucket is empty.
    pub fn pop_next(&mut self) -> Option<ScriptTask> {
        const FAIRNESS_SLOTS: [usize; 8] = [3, 2, 3, 1, 2, 1, 3, 0];
        let preferred = FAIRNESS_SLOTS[self.round_robin_cursor % FAIRNESS_SLOTS.len()];
        self.round_robin_cursor = self.round_robin_cursor.wrapping_add(1);

        if let Some(task) = self.buckets[preferred].pop_front() {
            return Some(task);
        }
        for idx in (0..4).rev() {
            if let Some(task) = self.buckets[idx].pop_front() {
                return Some(task);
            }
        }
        None
    }

    /// Returns `true` if `script_id` is currently blocked by cooldown at `current_tick`.
    pub fn is_in_cooldown(&self, script_id: &ScriptId, current_tick: u64) -> bool {
        self.accounting
            .get(script_id)
            .is_some_and(|a| a.cooldown_until_tick > current_tick)
    }

    /// Records a successful execution step and clears consecutive failures.
    pub fn record_success(&mut self, script_id: &ScriptId, fuel_spent: u64, duration_us: u64) {
        let acc = self.accounting.entry(script_id.clone()).or_default();
        acc.tasks_executed = acc.tasks_executed.saturating_add(1);
        acc.fuel_spent = acc.fuel_spent.saturating_add(fuel_spent);
        acc.total_duration_us = acc.total_duration_us.saturating_add(duration_us);
        acc.last_duration_us = duration_us;
        acc.consecutive_failures = 0;
    }

    /// Records a failure or budget exhaustion and returns the [`FailurePolicy`] action
    /// that the engine should enforce (if threshold reached or immediate budget policy).
    pub fn record_failure(
        &mut self,
        script_id: &ScriptId,
        current_tick: u64,
        fuel_spent: u64,
        duration_us: u64,
        budget_exceeded: bool,
    ) -> Option<FailurePolicy> {
        let acc = self.accounting.entry(script_id.clone()).or_default();
        acc.tasks_executed = acc.tasks_executed.saturating_add(1);
        acc.fuel_spent = acc.fuel_spent.saturating_add(fuel_spent);
        acc.total_duration_us = acc.total_duration_us.saturating_add(duration_us);
        acc.last_duration_us = duration_us;
        if budget_exceeded {
            acc.budget_exceeded_count = acc.budget_exceeded_count.saturating_add(1);
        }
        acc.consecutive_failures = acc.consecutive_failures.saturating_add(1);
        if budget_exceeded || acc.consecutive_failures >= self.max_consecutive_failures {
            if self.failure_policy == FailurePolicy::Cooldown {
                acc.cooldown_until_tick = current_tick.saturating_add(self.cooldown_ticks);
            }
            Some(self.failure_policy)
        } else {
            None
        }
    }

    /// Resets failure streak and cooldown when a script is explicitly resumed or reloaded.
    pub fn reset_script_health(&mut self, script_id: &ScriptId) {
        if let Some(acc) = self.accounting.get_mut(script_id) {
            acc.consecutive_failures = 0;
            acc.cooldown_until_tick = 0;
        }
    }

    /// Returns per-script execution accounting snapshot.
    pub fn accounting_of(&self, script_id: &ScriptId) -> ScriptAccounting {
        self.accounting.get(script_id).cloned().unwrap_or_default()
    }

    /// Removes accounting records when a script is completely removed.
    pub fn remove_script(&mut self, script_id: &ScriptId) {
        self.cancel_script_tasks(script_id);
        self.accounting.remove(script_id);
    }
}
