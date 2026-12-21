# Phase 2.0 — Worker Pool Architecture (`hg_core::worker_pool`)

## 1. Purpose

Provides a deterministic, bounded multi-threaded CPU task pool with explicit backpressure, cooperative cancellation, panic isolation, completion tracking, zero idle CPU spin, and graceful shutdown — sized to preserve OS/UI/audio headroom on consumer APUs (e.g., Ryzen 7 5825U 8C/16T).

## 2. Configuration

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerPoolConfig {
    /// Explicit worker count, or None to auto-size: `max(1, available_parallelism - reserved_threads)`.
    pub worker_count: Option<usize>,
    /// Threads reserved for OS/compositor/UI/main loop when auto-sizing (default: 2).
    pub reserved_threads: usize,
    /// Hard upper bound on auto-sized workers (default: 12; prevents oversubscription).
    pub max_workers: usize,
    /// Strict bounded capacity of the task submission queue (default: 512; valid: 1..=65_536).
    pub queue_capacity: usize,
    /// Base thread name prefix (spawned as `hg-worker-0`, `hg-worker-1`, ...).
    pub thread_name_prefix: String,
}
```

## 3. Architecture & Backpressure Model

```mermaid
flowchart LR
    submit["try_submit(task) / submit_timeout(task, dur)"] --> q["Bounded Queue<br/>Mutex<VecDeque<QueuedTask>> + Condvar<br/>(cap = queue_capacity)"]
    q --> w0["hg-worker-0 (catch_unwind)"]
    q --> w1["hg-worker-1 (catch_unwind)"]
    q --> wn["hg-worker-N (catch_unwind)"]
    w0 --> h["TaskHandle<R> (result / cancelled / panicked)"]
```

- **Zero extra dependencies by default:** Implemented with `std::sync::{Arc, Mutex, Condvar}` + `VecDeque<QueuedTask>` + `std::thread::JoinHandle` (`#![forbid(unsafe_code)]`). If Phase 2.9 benchmarks show lock contention under heavy micro-task submission, `crossbeam-channel` may be evaluated with measured data.
- **No unbounded queues:** When `queue.len() >= queue_capacity`:
  - `try_submit()` immediately returns `Err(EngineError::WorkerQueueFull { capacity })` (explicit backpressure).
  - `submit_timeout()` waits on `not_full: Condvar` up to `timeout`, then returns `Err(EngineError::WorkerQueueFull { capacity })`.
- **No idle spin:** Workers block cleanly on `not_empty: Condvar` when the queue is empty (`0%` idle CPU).

## 4. Public API Design

```rust
#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) { self.0.store(true, Ordering::Release); }
    pub fn is_cancelled(&self) -> bool { self.0.load(Ordering::Acquire) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TaskPriority {
    Low,
    #[default]
    Normal,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShutdownMode {
    #[default]
    CancelPending,
    Drain,
}

pub enum TaskOutcome<R> {
    Completed(R),
    Cancelled,
    Panicked(String), // Safe downcast of panic payload (&str / String / "unknown panic")
}

pub struct TaskHandle<R> { /* Arc<(Mutex<Option<TaskOutcome<R>>>, Condvar)> + CancelToken */ }

impl<R> TaskHandle<R> {
    pub fn is_finished(&self) -> bool;
    pub fn cancel(&self);
    pub fn try_take(&self) -> Option<TaskOutcome<R>>;
    pub fn wait(self) -> TaskOutcome<R>;
    pub fn wait_timeout(self, timeout: Duration) -> Result<TaskOutcome<R>, Self>;
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerPoolStats {
    pub worker_count: usize,
    pub queue_capacity: usize,
    pub queue_depth: usize,
    pub active_workers: usize,
    pub submitted: u64,
    pub completed: u64,
    pub cancelled: u64,
    pub panicked: u64,
    pub rejected: u64,
    pub shutting_down: bool,
}

impl WorkerPool {
    pub fn new(config: WorkerPoolConfig, metrics: &hg_performance::Registry) -> EngineResult<Self>;
    pub fn try_submit<F, R>(&self, task: F) -> EngineResult<TaskHandle<R>>
    where
        F: FnOnce(&CancelToken) -> R + Send + 'static,
        R: Send + 'static;
    pub fn try_submit_with_priority<F, R>(&self, priority: TaskPriority, task: F) -> EngineResult<TaskHandle<R>>
    where
        F: FnOnce(&CancelToken) -> R + Send + 'static,
        R: Send + 'static;
    pub fn stats(&self) -> WorkerPoolStats;
    pub fn shutdown(&mut self); // Calls shutdown_with_mode(ShutdownMode::CancelPending)
    pub fn shutdown_with_mode(&mut self, mode: ShutdownMode); // Drains or cancels pending, notifies all, joins every thread
}
```

## 5. Panic Isolation & Cancellation

1. Every task invocation executes inside `std::panic::catch_unwind(AssertUnwindSafe(|| task(&cancel_token)))`.
2. A panicking task **never kills a worker thread**. The pool:
   - Increments `panicked` counter (both internal atomic and `hg_performance::Counter`).
   - Emits a structured `tracing::error!` event (without leaking secrets).
   - Stores `TaskOutcome::Panicked(message)` in the caller's `TaskHandle`.
   - Continues serving subsequent tasks normally.
3. **Cooperative cancellation:** Before running a dequeued task, the worker checks `cancel_token.is_cancelled()`; if true, skips execution, increments `cancelled`, and resolves `TaskOutcome::Cancelled`. Tasks may also poll `token.is_cancelled()` during long loops.
4. **Deterministic shutdown:** Sets `shutting_down = true`, rejects all new submissions with `EngineError::PoolShuttingDown`, cancels queued unstarted tasks (resolving their `TaskHandle`s to `TaskOutcome::Cancelled` so `wait()` never hangs) or drains them under `ShutdownMode::Drain`, wakes all workers via `not_empty.notify_all()`, and joins every `JoinHandle`. `impl Drop for WorkerPool` calls `shutdown()` idempotently.
5. **Partial spawn failure & poison recovery:** If `thread::Builder::spawn` fails on worker `k`, `WorkerPool::new` immediately sets `shutting_down = true`, wakes and joins workers `0..k`, and returns `Err`. Workers recover from poisoned queue mutexes cleanly via `unwrap_or_else(|e| e.into_inner())`.

## 6. Integration with `hg-performance`

`WorkerPool` registers its counters/gauges against the engine-owned `hg_performance::Registry`:
- `hg.core.workers.submitted` (Sum)
- `hg.core.workers.completed` (Sum)
- `hg.core.workers.cancelled` (Sum)
- `hg.core.workers.panicked` (Sum)
- `hg.core.workers.rejected` (Sum)
- `hg.core.workers.queue_depth` (Gauge)
- `hg.core.workers.active` (Gauge)
