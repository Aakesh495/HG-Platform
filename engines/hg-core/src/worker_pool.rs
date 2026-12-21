//! Bounded multi-threaded CPU worker pool with cancellation and panic isolation.
//!
//! Implements the design in `docs/architecture/phase-2/WORKER_POOL.md`:
//! - Zero extra dependencies (`std::sync::{Arc, Mutex, Condvar}` + `VecDeque` + `JoinHandle`).
//! - Bounded queue with explicit backpressure (`try_submit` and `submit_timeout`).
//! - Priority queues (`High`, `Normal`, `Low`) with basic fairness to prevent starvation.
//! - Cooperative [`CancelToken`] cancellation before and during execution.
//! - Panic isolation via `catch_unwind` so a panicking task never kills a worker thread.
//! - Deterministic [`ShutdownMode::CancelPending`] and [`ShutdownMode::Drain`] teardown,
//!   partial thread-spawn rollback, poison recovery, and idempotent `Drop`.
//! - Live metrics registered on the engine-owned [`hg_performance::Registry`].

use std::any::Any;
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use hg_performance::{Counter, Gauge, Registry};
use serde::{Deserialize, Serialize};

use crate::error::{EngineError, EngineResult};

/// Default number of threads reserved for OS/compositor/UI/main loop when auto-sizing.
pub const DEFAULT_RESERVED_THREADS: usize = 2;
/// Default hard upper bound on auto-sized workers.
pub const DEFAULT_MAX_WORKERS: usize = 12;
/// Maximum allowed `max_workers` configuration value.
pub const MAX_ALLOWED_WORKERS: usize = 256;
/// Default bounded task submission queue capacity.
pub const DEFAULT_QUEUE_CAPACITY: usize = 512;
/// Maximum allowed bounded task submission queue capacity.
pub const MAX_QUEUE_CAPACITY: usize = 65_536;
/// Default OS thread name prefix.
pub const DEFAULT_THREAD_NAME_PREFIX: &str = "hg-worker";

/// Configuration for [`WorkerPool`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerPoolConfig {
    /// Explicit worker count, or `None` to auto-size:
    /// `clamp(available_parallelism - reserved_threads, 1, max_workers)`.
    pub worker_count: Option<usize>,
    /// Threads reserved for OS/compositor/UI/main loop when auto-sizing (default: `2`).
    pub reserved_threads: usize,
    /// Hard upper bound on workers (default: `12`; valid: `1..=256`).
    pub max_workers: usize,
    /// Strict bounded capacity of the submission queue (default: `512`; valid: `1..=65_536`).
    pub queue_capacity: usize,
    /// Base thread name prefix (spawned as `<prefix>-0`, `<prefix>-1`, ...).
    pub thread_name_prefix: String,
}

impl Default for WorkerPoolConfig {
    fn default() -> Self {
        Self {
            worker_count: None,
            reserved_threads: DEFAULT_RESERVED_THREADS,
            max_workers: DEFAULT_MAX_WORKERS,
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
            thread_name_prefix: DEFAULT_THREAD_NAME_PREFIX.to_owned(),
        }
    }
}

impl WorkerPoolConfig {
    /// Validates worker pool configuration bounds.
    pub fn validate(&self) -> EngineResult<()> {
        if self.max_workers == 0 || self.max_workers > MAX_ALLOWED_WORKERS {
            return Err(EngineError::InvalidWorkerConfig {
                message: format!(
                    "max_workers {} must be within 1..={MAX_ALLOWED_WORKERS}",
                    self.max_workers
                ),
            });
        }
        if let Some(count) = self.worker_count {
            if count == 0 || count > self.max_workers {
                return Err(EngineError::InvalidWorkerConfig {
                    message: format!(
                        "worker_count {count} must be within 1..={}",
                        self.max_workers
                    ),
                });
            }
        }
        if self.queue_capacity == 0 || self.queue_capacity > MAX_QUEUE_CAPACITY {
            return Err(EngineError::InvalidWorkerConfig {
                message: format!(
                    "queue_capacity {} must be within 1..={MAX_QUEUE_CAPACITY}",
                    self.queue_capacity
                ),
            });
        }
        if self.thread_name_prefix.trim().is_empty() {
            return Err(EngineError::InvalidWorkerConfig {
                message: "thread_name_prefix must not be empty".to_owned(),
            });
        }
        Ok(())
    }

    /// Computes the resolved worker thread count respecting core headroom and `max_workers`.
    pub fn resolved_worker_count(&self) -> usize {
        match self.worker_count {
            Some(n) => n.max(1).min(self.max_workers),
            None => {
                let detected = thread::available_parallelism()
                    .map(|n| n.get())
                    .unwrap_or(2);
                detected
                    .saturating_sub(self.reserved_threads)
                    .max(1)
                    .min(self.max_workers)
            }
        }
    }
}

/// Execution priority for tasks submitted to [`WorkerPool`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TaskPriority {
    /// Low-priority background work.
    Low,
    /// Standard priority (default).
    #[default]
    Normal,
    /// High-priority urgent work.
    High,
}

/// Shutdown policy controlling pending unstarted tasks in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShutdownMode {
    /// Cancel all queued unstarted tasks immediately (default).
    #[default]
    CancelPending,
    /// Finish executing all currently queued tasks before exiting workers.
    Drain,
}

/// Cooperative cancellation token shared with a running or queued task.
#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    /// Creates a new non-cancelled token.
    pub fn new() -> Self {
        Self::default()
    }

    /// Signals cancellation with `Release` ordering.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Returns `true` if cancellation has been requested (`Acquire` ordering).
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Terminal outcome of a task submitted to [`WorkerPool`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskOutcome<R> {
    /// Task returned normally.
    Completed(R),
    /// Task was cancelled before starting (or cancelled during shutdown).
    Cancelled,
    /// Task panicked; worker thread remained healthy.
    Panicked(String),
}

struct TaskSlot<R> {
    result: Mutex<Option<TaskOutcome<R>>>,
    ready: Condvar,
}

impl<R> TaskSlot<R> {
    fn new() -> Self {
        Self {
            result: Mutex::new(None),
            ready: Condvar::new(),
        }
    }

    fn resolve(&self, outcome: TaskOutcome<R>) {
        let mut guard = self.result.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(outcome);
            self.ready.notify_all();
        }
    }
}

/// Handle used to query, cancel, or await completion of a submitted task.
pub struct TaskHandle<R> {
    slot: Arc<TaskSlot<R>>,
    token: CancelToken,
}

impl<R> TaskHandle<R> {
    /// Returns `true` if the task outcome is ready.
    pub fn is_finished(&self) -> bool {
        let guard = self.slot.result.lock().unwrap_or_else(|e| e.into_inner());
        guard.is_some()
    }

    /// Requests cooperative cancellation of this task.
    pub fn cancel(&self) {
        self.token.cancel();
    }

    /// Returns a clone of this task's [`CancelToken`].
    pub fn cancel_token(&self) -> CancelToken {
        self.token.clone()
    }

    /// Takes the outcome if the task has already finished, without blocking.
    pub fn try_take(&self) -> Option<TaskOutcome<R>> {
        let mut guard = self.slot.result.lock().unwrap_or_else(|e| e.into_inner());
        guard.take()
    }

    /// Blocks until the task finishes and returns its outcome.
    pub fn wait(self) -> TaskOutcome<R> {
        let mut guard = self.slot.result.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(outcome) = guard.take() {
                return outcome;
            }
            guard = self
                .slot
                .ready
                .wait(guard)
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Blocks up to `timeout` waiting for the task outcome.
    ///
    /// If `Instant::now().checked_add(timeout)` overflows (for example, `Duration::MAX`),
    /// waits until the task completes without panicking.
    pub fn wait_timeout(self, timeout: Duration) -> Result<TaskOutcome<R>, Self> {
        let deadline = Instant::now().checked_add(timeout);
        let mut guard = self.slot.result.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(outcome) = guard.take() {
                return Ok(outcome);
            }
            let Some(end) = deadline else {
                guard = self
                    .slot
                    .ready
                    .wait(guard)
                    .unwrap_or_else(|e| e.into_inner());
                continue;
            };
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                drop(guard);
                return Err(self);
            }
            let (next_guard, _) = self
                .slot
                .ready
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|e| e.into_inner());
            guard = next_guard;
        }
    }
}

/// Snapshot of [`WorkerPool`] queue depth and cumulative execution statistics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerPoolStats {
    /// Number of spawned worker threads.
    pub worker_count: usize,
    /// Maximum bounded task queue capacity.
    pub queue_capacity: usize,
    /// Current number of pending queued tasks.
    pub queue_depth: usize,
    /// Current number of workers actively executing a task.
    pub active_workers: usize,
    /// Total accepted task submissions.
    pub submitted: u64,
    /// Total tasks completed without panic or cancellation.
    pub completed: u64,
    /// Total tasks cancelled before executing or during shutdown.
    pub cancelled: u64,
    /// Total tasks that panicked (isolated cleanly).
    pub panicked: u64,
    /// Total task submissions rejected due to full queue or shutdown.
    pub rejected: u64,
    /// Whether shutdown has been initiated.
    pub shutting_down: bool,
}

type TaskFn = Box<dyn FnOnce(&CancelToken) + Send + 'static>;
type CancelFn = Box<dyn FnOnce() + Send + 'static>;

struct QueuedTask {
    token: CancelToken,
    run: TaskFn,
    on_cancel: CancelFn,
}

struct QueueState {
    high: VecDeque<QueuedTask>,
    normal: VecDeque<QueuedTask>,
    low: VecDeque<QueuedTask>,
    shutting_down: bool,
    cancel_pending: bool,
    high_streak: u8,
}

impl QueueState {
    fn len(&self) -> usize {
        self.high.len() + self.normal.len() + self.low.len()
    }

    fn push(&mut self, priority: TaskPriority, task: QueuedTask) {
        match priority {
            TaskPriority::High => self.high.push_back(task),
            TaskPriority::Normal => self.normal.push_back(task),
            TaskPriority::Low => self.low.push_back(task),
        }
    }

    /// Pops the next task honoring priority while preventing starvation of lower queues.
    fn pop(&mut self) -> Option<QueuedTask> {
        if self.high_streak >= 4 {
            self.high_streak = 0;
            if let Some(t) = self.normal.pop_front() {
                return Some(t);
            }
            if let Some(t) = self.low.pop_front() {
                return Some(t);
            }
        }
        if let Some(t) = self.high.pop_front() {
            self.high_streak = self.high_streak.saturating_add(1);
            return Some(t);
        }
        self.high_streak = 0;
        if let Some(t) = self.normal.pop_front() {
            return Some(t);
        }
        self.low.pop_front()
    }

    fn drain_all_pending(&mut self) -> Vec<QueuedTask> {
        let mut drained = Vec::with_capacity(self.len());
        drained.extend(self.high.drain(..));
        drained.extend(self.normal.drain(..));
        drained.extend(self.low.drain(..));
        drained
    }
}

struct PoolMetrics {
    submitted: Counter,
    completed: Counter,
    cancelled: Counter,
    panicked: Counter,
    rejected: Counter,
    queue_depth: Gauge,
    active: Gauge,
}

impl PoolMetrics {
    fn register(registry: &Registry) -> Self {
        Self {
            submitted: registry.counter("hg.core.workers.submitted", &[]),
            completed: registry.counter("hg.core.workers.completed", &[]),
            cancelled: registry.counter("hg.core.workers.cancelled", &[]),
            panicked: registry.counter("hg.core.workers.panicked", &[]),
            rejected: registry.counter("hg.core.workers.rejected", &[]),
            queue_depth: registry.gauge("hg.core.workers.queue_depth", &[]),
            active: registry.gauge("hg.core.workers.active", &[]),
        }
    }
}

struct PoolCounters {
    active_workers: AtomicUsize,
    submitted: AtomicU64,
    completed: AtomicU64,
    cancelled: AtomicU64,
    panicked: AtomicU64,
    rejected: AtomicU64,
}

impl PoolCounters {
    fn new() -> Self {
        Self {
            active_workers: AtomicUsize::new(0),
            submitted: AtomicU64::new(0),
            completed: AtomicU64::new(0),
            cancelled: AtomicU64::new(0),
            panicked: AtomicU64::new(0),
            rejected: AtomicU64::new(0),
        }
    }
}

struct SharedPool {
    queue_capacity: usize,
    queue: Mutex<QueueState>,
    not_empty: Condvar,
    not_full: Condvar,
    counters: PoolCounters,
    metrics: PoolMetrics,
}

impl SharedPool {
    fn lock_queue(&self) -> std::sync::MutexGuard<'_, QueueState> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn record_queue_depth(&self, depth: usize) {
        self.metrics.queue_depth.set(depth as f64);
    }

    fn worker_loop(self: Arc<Self>) {
        loop {
            let task = {
                let mut q = self.lock_queue();
                loop {
                    if q.cancel_pending {
                        return;
                    }
                    if let Some(task) = q.pop() {
                        let depth = q.len();
                        self.record_queue_depth(depth);
                        self.not_full.notify_one();
                        break task;
                    }
                    if q.shutting_down {
                        return;
                    }
                    q = self.not_empty.wait(q).unwrap_or_else(|e| e.into_inner());
                }
            };

            if task.token.is_cancelled() {
                self.counters.cancelled.fetch_add(1, Ordering::Release);
                self.metrics.cancelled.add(1);
                (task.on_cancel)();
                continue;
            }

            let active = self.counters.active_workers.fetch_add(1, Ordering::Relaxed) + 1;
            self.metrics.active.set(active as f64);

            (task.run)(&task.token);

            let active_after = self.counters.active_workers.fetch_sub(1, Ordering::Relaxed) - 1;
            self.metrics.active.set(active_after as f64);
        }
    }
}

/// Deterministic, bounded multi-threaded CPU worker pool.
pub struct WorkerPool {
    shared: Arc<SharedPool>,
    workers: Vec<JoinHandle<()>>,
}

impl WorkerPool {
    /// Creates and spawns a bounded worker pool registered against `metrics`.
    ///
    /// If spawning worker `k` fails, already-spawned workers `0..k` are shut down and
    /// joined cleanly before returning [`EngineError::WorkerSpawnFailed`].
    pub fn new(config: WorkerPoolConfig, metrics: &Registry) -> EngineResult<Self> {
        config.validate()?;
        let worker_count = config.resolved_worker_count();
        let shared = Arc::new(SharedPool {
            queue_capacity: config.queue_capacity,
            queue: Mutex::new(QueueState {
                high: VecDeque::new(),
                normal: VecDeque::new(),
                low: VecDeque::new(),
                shutting_down: false,
                cancel_pending: false,
                high_streak: 0,
            }),
            not_empty: Condvar::new(),
            not_full: Condvar::new(),
            counters: PoolCounters::new(),
            metrics: PoolMetrics::register(metrics),
        });

        let mut workers = Vec::with_capacity(worker_count);
        for idx in 0..worker_count {
            let name = format!("{}-{idx}", config.thread_name_prefix);
            let pool_ref = Arc::clone(&shared);
            match thread::Builder::new()
                .name(name.clone())
                .spawn(move || pool_ref.worker_loop())
            {
                Ok(handle) => workers.push(handle),
                Err(err) => {
                    {
                        let mut q = shared.lock_queue();
                        q.shutting_down = true;
                        q.cancel_pending = true;
                    }
                    shared.not_empty.notify_all();
                    shared.not_full.notify_all();
                    for handle in workers {
                        let _ = handle.join();
                    }
                    return Err(EngineError::WorkerSpawnFailed {
                        name,
                        message: err.to_string(),
                    });
                }
            }
        }

        Ok(Self { shared, workers })
    }

    /// Submits a normal-priority task without blocking.
    pub fn try_submit<F, R>(&self, task: F) -> EngineResult<TaskHandle<R>>
    where
        F: FnOnce(&CancelToken) -> R + Send + 'static,
        R: Send + 'static,
    {
        self.try_submit_with_priority(TaskPriority::Normal, task)
    }

    /// Submits a task with explicit [`TaskPriority`] without blocking.
    pub fn try_submit_with_priority<F, R>(
        &self,
        priority: TaskPriority,
        task: F,
    ) -> EngineResult<TaskHandle<R>>
    where
        F: FnOnce(&CancelToken) -> R + Send + 'static,
        R: Send + 'static,
    {
        self.submit_internal(priority, task, Duration::ZERO)
    }

    /// Submits a task, waiting up to `timeout` if the bounded queue is currently full.
    pub fn submit_timeout<F, R>(&self, task: F, timeout: Duration) -> EngineResult<TaskHandle<R>>
    where
        F: FnOnce(&CancelToken) -> R + Send + 'static,
        R: Send + 'static,
    {
        self.submit_internal(TaskPriority::Normal, task, timeout)
    }

    fn submit_internal<F, R>(
        &self,
        priority: TaskPriority,
        task: F,
        timeout: Duration,
    ) -> EngineResult<TaskHandle<R>>
    where
        F: FnOnce(&CancelToken) -> R + Send + 'static,
        R: Send + 'static,
    {
        let has_timeout = !timeout.is_zero();
        let deadline = if has_timeout {
            Instant::now().checked_add(timeout)
        } else {
            None
        };

        let mut q = self.shared.lock_queue();
        loop {
            if q.shutting_down {
                self.shared
                    .counters
                    .rejected
                    .fetch_add(1, Ordering::Relaxed);
                self.shared.metrics.rejected.add(1);
                return Err(EngineError::PoolShuttingDown);
            }
            if q.len() < self.shared.queue_capacity {
                break;
            }
            if !has_timeout {
                self.shared
                    .counters
                    .rejected
                    .fetch_add(1, Ordering::Relaxed);
                self.shared.metrics.rejected.add(1);
                return Err(EngineError::WorkerQueueFull {
                    capacity: self.shared.queue_capacity,
                });
            }
            let Some(end) = deadline else {
                q = self
                    .shared
                    .not_full
                    .wait(q)
                    .unwrap_or_else(|e| e.into_inner());
                continue;
            };
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.shared
                    .counters
                    .rejected
                    .fetch_add(1, Ordering::Relaxed);
                self.shared.metrics.rejected.add(1);
                return Err(EngineError::WorkerQueueFull {
                    capacity: self.shared.queue_capacity,
                });
            }
            let (next_q, _) = self
                .shared
                .not_full
                .wait_timeout(q, remaining)
                .unwrap_or_else(|e| e.into_inner());
            q = next_q;
        }

        let token = CancelToken::new();
        let slot = Arc::new(TaskSlot::new());
        let run_slot = Arc::clone(&slot);
        let cancel_slot = Arc::clone(&slot);
        let shared_for_task = Arc::clone(&self.shared);

        let queued = QueuedTask {
            token: token.clone(),
            run: Box::new(
                move |tok| match catch_unwind(AssertUnwindSafe(|| task(tok))) {
                    Ok(value) => {
                        shared_for_task
                            .counters
                            .completed
                            .fetch_add(1, Ordering::Release);
                        shared_for_task.metrics.completed.add(1);
                        run_slot.resolve(TaskOutcome::Completed(value));
                    }
                    Err(payload) => {
                        let msg = format_panic_payload(payload.as_ref()).to_owned();
                        tracing::error!(error = %msg, "worker pool task panicked (isolated)");
                        shared_for_task
                            .counters
                            .panicked
                            .fetch_add(1, Ordering::Release);
                        shared_for_task.metrics.panicked.add(1);
                        run_slot.resolve(TaskOutcome::Panicked(msg));
                    }
                },
            ),
            on_cancel: Box::new(move || {
                cancel_slot.resolve(TaskOutcome::Cancelled);
            }),
        };

        q.push(priority, queued);
        let depth = q.len();
        self.shared.record_queue_depth(depth);
        self.shared
            .counters
            .submitted
            .fetch_add(1, Ordering::Relaxed);
        self.shared.metrics.submitted.add(1);
        self.shared.not_empty.notify_one();

        Ok(TaskHandle { slot, token })
    }

    /// Returns a snapshot of pool statistics.
    pub fn stats(&self) -> WorkerPoolStats {
        let q = self.shared.lock_queue();
        let queue_depth = q.len();
        let shutting_down = q.shutting_down;
        drop(q);

        WorkerPoolStats {
            worker_count: self.workers.len(),
            queue_capacity: self.shared.queue_capacity,
            queue_depth,
            active_workers: self.shared.counters.active_workers.load(Ordering::Relaxed),
            submitted: self.shared.counters.submitted.load(Ordering::Relaxed),
            completed: self.shared.counters.completed.load(Ordering::Relaxed),
            cancelled: self.shared.counters.cancelled.load(Ordering::Relaxed),
            panicked: self.shared.counters.panicked.load(Ordering::Relaxed),
            rejected: self.shared.counters.rejected.load(Ordering::Relaxed),
            shutting_down,
        }
    }

    /// Shuts down the pool using [`ShutdownMode::CancelPending`] and joins all workers.
    pub fn shutdown(&mut self) {
        self.shutdown_with_mode(ShutdownMode::CancelPending);
    }

    /// Shuts down the pool with explicit [`ShutdownMode`] and joins all worker threads.
    ///
    /// Safe to call repeatedly.
    pub fn shutdown_with_mode(&mut self, mode: ShutdownMode) {
        let pending_to_cancel = {
            let mut q = self.shared.lock_queue();
            q.shutting_down = true;
            if mode == ShutdownMode::CancelPending {
                q.cancel_pending = true;
                let drained = q.drain_all_pending();
                self.shared.record_queue_depth(0);
                drained
            } else {
                Vec::new()
            }
        };

        // Wake all blocked producers and workers before resolving cancelled handles.
        self.shared.not_empty.notify_all();
        self.shared.not_full.notify_all();

        for task in pending_to_cancel {
            task.token.cancel();
            self.shared
                .counters
                .cancelled
                .fetch_add(1, Ordering::Release);
            self.shared.metrics.cancelled.add(1);
            (task.on_cancel)();
        }

        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn format_panic_payload(payload: &(dyn Any + Send)) -> &str {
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
    use std::sync::Barrier;

    fn test_pool(workers: usize, queue_capacity: usize) -> (WorkerPool, Registry) {
        let reg = Registry::new();
        let cfg = WorkerPoolConfig {
            worker_count: Some(workers),
            queue_capacity,
            ..WorkerPoolConfig::default()
        };
        let pool = WorkerPool::new(cfg, &reg).unwrap();
        (pool, reg)
    }

    #[test]
    fn config_validation_and_headroom_auto_sizing() {
        let default = WorkerPoolConfig::default();
        assert!(default.validate().is_ok());
        assert!(default.resolved_worker_count() >= 1);
        assert!(default.resolved_worker_count() <= default.max_workers);

        assert!(WorkerPoolConfig {
            worker_count: Some(0),
            ..default.clone()
        }
        .validate()
        .is_err());
        assert!(WorkerPoolConfig {
            queue_capacity: 0,
            ..default.clone()
        }
        .validate()
        .is_err());
        assert!(WorkerPoolConfig {
            max_workers: 0,
            ..default.clone()
        }
        .validate()
        .is_err());
        assert!(WorkerPoolConfig {
            thread_name_prefix: "   ".to_owned(),
            ..default
        }
        .validate()
        .is_err());
    }

    #[test]
    fn executes_tasks_and_updates_metrics_registry() {
        let (mut pool, reg) = test_pool(2, 16);
        let h1 = pool.try_submit(|_| 21 * 2).unwrap();
        let h2 = pool
            .try_submit_with_priority(TaskPriority::High, |_| "done")
            .unwrap();

        assert_eq!(h1.wait(), TaskOutcome::Completed(42));
        assert_eq!(h2.wait(), TaskOutcome::Completed("done"));

        let stats = pool.stats();
        assert_eq!(stats.submitted, 2);
        assert_eq!(stats.completed, 2);
        assert_eq!(stats.panicked, 0);
        assert_eq!(stats.cancelled, 0);
        assert_eq!(reg.counter("hg.core.workers.completed", &[]).get(), 2);

        pool.shutdown();
        // Repeated shutdown is safe.
        pool.shutdown();
    }

    #[test]
    fn bounded_queue_backpressure_and_submit_timeout() {
        let (mut pool, _reg) = test_pool(1, 1);
        let gate = Arc::new(Barrier::new(2));
        let gate_worker = Arc::clone(&gate);

        // Occupy the single worker thread.
        let running = pool
            .try_submit(move |_| {
                gate_worker.wait();
                1u32
            })
            .unwrap();

        // Wait until the worker actually started holding the barrier.
        while pool.stats().active_workers == 0 {
            thread::yield_now();
        }

        // Fill the single queue slot.
        let queued = pool.try_submit(|_| 2u32).unwrap();

        // Next try_submit hits WorkerQueueFull immediately.
        assert_eq!(
            pool.try_submit(|_| 3u32).err(),
            Some(EngineError::WorkerQueueFull { capacity: 1 })
        );

        // submit_timeout also times out while queue remains full.
        assert_eq!(
            pool.submit_timeout(|_| 4u32, Duration::from_millis(20))
                .err(),
            Some(EngineError::WorkerQueueFull { capacity: 1 })
        );
        assert_eq!(pool.stats().rejected, 2);

        // Release worker and verify tasks complete cleanly.
        gate.wait();
        assert_eq!(running.wait(), TaskOutcome::Completed(1));
        assert_eq!(queued.wait(), TaskOutcome::Completed(2));
        pool.shutdown();
    }

    #[test]
    fn panicking_task_is_isolated_and_worker_continues() {
        let (mut pool, _reg) = test_pool(1, 8);
        let boom = pool
            .try_submit(|_| -> u32 { panic!("intentional task panic") })
            .unwrap();
        match boom.wait() {
            TaskOutcome::Panicked(msg) => assert!(msg.contains("intentional task panic")),
            other => panic!("expected Panicked, got {other:?}"),
        }

        let healthy = pool.try_submit(|_| 99u32).unwrap();
        assert_eq!(healthy.wait(), TaskOutcome::Completed(99));
        assert_eq!(pool.stats().panicked, 1);
        assert_eq!(pool.stats().completed, 1);
        pool.shutdown();
    }

    #[test]
    fn cancellation_before_start_and_during_cancel_pending_shutdown() {
        let (mut pool, _reg) = test_pool(1, 8);
        let gate = Arc::new(Barrier::new(2));
        let gate_worker = Arc::clone(&gate);

        let blocker = pool
            .try_submit(move |_| {
                gate_worker.wait();
                true
            })
            .unwrap();

        while pool.stats().active_workers == 0 {
            thread::yield_now();
        }

        let cancelled_early = pool.try_submit(|_| 1u32).unwrap();
        cancelled_early.cancel();

        let pending_shutdown = pool.try_submit(|_| 2u32).unwrap();

        // Cancel pending tasks while blocker completes on shutdown.
        let gate_release = thread::spawn(move || {
            thread::sleep(Duration::from_millis(10));
            gate.wait();
        });
        pool.shutdown_with_mode(ShutdownMode::CancelPending);
        gate_release.join().unwrap();

        assert_eq!(blocker.wait(), TaskOutcome::Completed(true));
        assert_eq!(cancelled_early.wait(), TaskOutcome::Cancelled);
        assert_eq!(pending_shutdown.wait(), TaskOutcome::Cancelled);
        assert_eq!(
            pool.try_submit(|_| 3u32).err(),
            Some(EngineError::PoolShuttingDown)
        );
    }

    #[test]
    fn shutdown_drain_completes_queued_tasks() {
        let (mut pool, _reg) = test_pool(2, 32);
        let handles: Vec<_> = (0..16)
            .map(|i| pool.try_submit(move |_| i * 2).unwrap())
            .collect();
        pool.shutdown_with_mode(ShutdownMode::Drain);

        for (i, h) in handles.into_iter().enumerate() {
            assert_eq!(h.wait(), TaskOutcome::Completed(i * 2));
        }
        assert_eq!(pool.stats().completed, 16);
    }

    #[test]
    fn duration_max_timeouts_do_not_panic() {
        let (mut pool, _reg) = test_pool(1, 4);
        let handle = pool.submit_timeout(|_| 42u32, Duration::MAX).unwrap();
        assert_eq!(
            handle.wait_timeout(Duration::MAX).ok(),
            Some(TaskOutcome::Completed(42))
        );
        pool.shutdown();
    }

    #[test]
    fn repeated_create_and_destroy_cycles_clean_up_threads() {
        for _ in 0..20 {
            let (mut pool, _reg) = test_pool(2, 16);
            let h = pool.try_submit(|_| 7u32).unwrap();
            assert_eq!(h.wait(), TaskOutcome::Completed(7));
            pool.shutdown();
        }
    }
}
