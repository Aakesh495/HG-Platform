# Phase 2.0 — Engine Lifecycle Design (`hg_core::lifecycle`)

## 1. Purpose

Provides an explicit, deterministic state machine governing engine startup, pause/resume, error recovery, and reverse-order shutdown. Reuses the transition-validation design pattern established in `hg_runtime_api::RuntimeState`, specialized for an in-process engine rather than an external OS process.

## 2. State Diagram

```mermaid
stateDiagram-v2
    [*] --> Created
    Created --> Initializing : initialize()
    Created --> ShuttingDown : shutdown()
    Created --> Failed : fail()
    Initializing --> Initialized : all subsystems ok
    Initializing --> Failed : init error (unwind started subsystems)

    Initialized --> Starting : start()
    Initialized --> ShuttingDown : shutdown()
    Initialized --> Failed : fail()
    Starting --> Running : all subsystems started
    Starting --> Failed : start error (unwind started subsystems)

    Running --> Paused : pause()
    Running --> ShuttingDown : shutdown()
    Running --> Failed : fail()
    Paused --> Running : resume()
    Paused --> ShuttingDown : shutdown()
    Paused --> Failed : fail()

    Failed --> ShuttingDown : shutdown()

    ShuttingDown --> Stopped : reverse teardown complete
    Stopped --> [*]
```

### Legal Transitions Table

| From | Allowed `to` states | Invalid Example |
|---|---|---|
| `Created` | `Initializing`, `ShuttingDown`, `Failed` | `Created → Running` (rejected) |
| `Initializing` | `Initialized`, `Failed` | `Initializing → Paused` (rejected) |
| `Initialized` | `Starting`, `ShuttingDown`, `Failed` | `Initialized → Running` (rejected) |
| `Starting` | `Running`, `Failed` | `Starting → Paused` (rejected) |
| `Running` | `Paused`, `ShuttingDown`, `Failed` | `Running → Initializing` (rejected) |
| `Paused` | `Running`, `ShuttingDown`, `Failed` | `Paused → Starting` (rejected) |
| `Failed` | `ShuttingDown` | `Failed → Running` (rejected; must shut down cleanly) |
| `ShuttingDown` | `Stopped` | `ShuttingDown → Running` (rejected) |
| `Stopped` | *(terminal)* | Any transition from `Stopped` rejected (create a fresh `Engine`) |

## 3. Public API Design

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EngineState {
    Created,
    Initializing,
    Initialized,
    Starting,
    Running,
    Paused,
    ShuttingDown,
    Stopped,
    Failed,
}

impl EngineState {
    pub fn can_transition_to(self, next: Self) -> bool { /* exact table above */ }
    pub fn is_active(self) -> bool { matches!(self, Self::Running | Self::Paused) }
    pub fn is_terminal(self) -> bool { matches!(self, Self::Stopped) }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LifecycleEvent {
    pub from: EngineState,
    pub to: EngineState,
    pub timestamp_ns: u64,   // monotonic offset from engine creation
    pub reason: Option<String>,
}

pub struct EngineLifecycle {
    state: EngineState,
    created_at: std::time::Instant,
    last_error: Option<String>,
    history: VecDeque<LifecycleEvent>, // bounded by EngineConfig::lifecycle_history_capacity (default: 64)
}
```

### Strict State Transitions vs Idempotent Operations

- **Low-level transition (`transition_to(next)`):** Strictly enforces the Legal Transitions Table above. Self-transitions (e.g., `Paused -> Paused`) and transitions out of `Stopped` return `Err(EngineError::InvalidTransition { from, to })` without mutating state or emitting an event.
- **High-level lifecycle operations:**
  - `pause()`: From `Running`, transitions to `Paused`. From `Paused`, **idempotent no-op** returning `Ok(false)` (no duplicate event). From any other state, returns `Err(EngineError::InvalidTransition { from, to: EngineState::Paused })`.
  - `resume()`: From `Paused`, transitions to `Running`. From `Running`, **idempotent no-op** returning `Ok(false)` (no duplicate event). From any other state, returns `Err(EngineError::InvalidTransition { from, to: EngineState::Running })`.
  - `shutdown()`: From `Created | Initialized | Running | Paused | Failed`, transitions `-> ShuttingDown -> Stopped` (running an optional cleanup closure safely during teardown). From `ShuttingDown` or `Stopped`, **idempotent no-op** returning `Ok(false)` (never double-runs cleanup). From `Initializing` or `Starting`, transitions `-> Failed -> ShuttingDown -> Stopped` safely.
  - `fail(reason)`: From any state except `Failed` and `Stopped`, records `last_error = Some(reason)` and transitions to `Failed`. From `Failed`, updates/preserves error safely as an idempotent no-op returning `Ok(false)` (does not lose the primary failure reason). From `Stopped`, returns `Err(EngineError::InvalidTransition { from: EngineState::Stopped, to: EngineState::Failed })`.
  - **Safe cleanup failure handling:** If a cleanup hook returns an error during `shutdown()`, `EngineLifecycle` still transitions to `Stopped` (never stranded in `ShuttingDown`), records the error in `last_error`, and returns `Err(EngineError::ShutdownFailed { ... })`.

## 4. Error Propagation & Deterministic Teardown

1. Every low-level transition validates `state.can_transition_to(next)` and returns `Err(EngineError::InvalidTransition { from, to })` on violation without mutating state.
2. When `Initializing → Initialized` or `Starting → Running` fails on subsystem `k`, `Engine` records the error, transitions to `Failed`, and **immediately shuts down subsystems `0..k` in exact reverse order** while collecting secondary teardown errors without panicking.
3. `EngineLifecycle` emits `LifecycleEvent` both to its bounded history ring (for `EngineDiagnostics`) and to the typed `EventBus` (for observers, starting in Phase 2.4) **after** updating internal state, never holding any lock while invoking callbacks.
4. `impl Drop for Engine` checks `!matches!(state, EngineState::Stopped)`: if dropped early, it executes a best-effort idempotent `shutdown()` sequence (logs via `tracing::warn!`, never panics inside `Drop`).

## 5. Thread Safety

- Lifecycle transitions are serialized via `&mut self` on the engine owner thread (`Engine`), guaranteeing deterministic ordering.
- Diagnostic readers receive an immutable `EngineState` snapshot (or `Arc<AtomicU8>` mirror for non-blocking cross-thread inspection of `EngineState` during worker shutdown checks).
