# Phase 2.0 — Memory Budget System Design (`hg_core::memory`)

## 1. Purpose

Provides explicit, safe, per-subsystem memory budget configuration, atomic byte accounting, soft/hard limit violation detection, cleanup notifications, and structured reporting — **without** implementing a custom global allocator (standard Rust `System` allocator stays untouched; accounting is explicit and zero-overhead on unrelated code).

## 2. Configuration & Thresholds

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetConfig {
    /// Global engine memory ceiling across all tracked subsystems (bytes).
    pub global_hard_limit_bytes: u64,
    /// Global warning threshold ratio (default: 0.85 => 85%).
    pub global_soft_ratio: f32,
    /// Per-subsystem overrides (soft_limit <= hard_limit <= global_hard_limit).
    pub subsystems: HashMap<String, SubsystemBudgetLimit>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsystemBudgetLimit {
    pub soft_limit_bytes: u64,
    pub hard_limit_bytes: u64,
}
```

Validation rules:
- `global_hard_limit_bytes > 0`
- `global_soft_ratio.is_finite()` and `0.0 < global_soft_ratio <= 1.0`
- For every subsystem: `soft_limit_bytes <= hard_limit_bytes` and `hard_limit_bytes <= global_hard_limit_bytes`.

## 3. Architecture & Accounting Model

```mermaid
flowchart TD
    caller["Subsystem / ResourceStore"] --> try_res["try_reserve(subsystem, bytes)"]
    try_res --> sub_chk{"subsystem_used + bytes<br/><= subsystem_hard?"}
    sub_chk -->|no| deny["Err(MemoryBudgetExceeded)<br/>+ violation counter + event"]
    sub_chk -->|yes| glob_chk{"global_used + bytes<br/><= global_hard?"}
    glob_chk -->|no| rollback["rollback subsystem atomic<br/>+ Err(MemoryBudgetExceeded)"]
    glob_chk -->|yes| ok["Ok(BudgetGuard)<br/>check soft cap => emit SoftLimitWarning"]
```

- **Race-free atomic CAS:** Both per-subsystem `used_bytes: AtomicU64` and global `total_used_bytes: AtomicU64` use compare-exchange loops (`compare_exchange_weak`) so concurrent allocations across workers can **never** overshoot a hard limit simultaneously. `peak_bytes` (`fetch_max`) is updated **only after both checks succeed**, never on rolled-back attempts. Zero-byte reservations succeed as a no-op; unregistered subsystems return `Err(EngineError::UnknownSubsystem)`.
- **No double-release or underflow:** `try_reserve()` returns an RAII `BudgetGuard<'a>` (or `OwnedBudgetToken` holding `Arc` for long-lived `ResourceStore` entries). Dropping the token releases the exact reserved byte count **once** (`debug_assert` + `saturating_sub` safety).
- **Cleanup notification hook:** When a soft limit is crossed or a hard limit denies a reservation, `MemoryBudgetManager` publishes a `BudgetEvent` (bounded!) onto an optionally attached `EventBus` (via `set_event_bus` or notification callback after releasing all locks) so subsystems (e.g., future chunk/texture caches) can shed non-essential memory safely.

## 4. Public API Design

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetEvent {
    pub subsystem: String,
    pub kind: BudgetEventKind, // SoftLimitReached | HardLimitExceeded
    pub requested_bytes: u64,
    pub used_bytes: u64,
    pub limit_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsystemBudgetReport {
    pub subsystem: String,
    pub used_bytes: u64,
    pub peak_bytes: u64,
    pub soft_limit_bytes: u64,
    pub hard_limit_bytes: u64,
    pub reservations: u64,
    pub violations: u64,
    pub over_soft_limit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryBudgetReport {
    pub global_used_bytes: u64,
    pub global_peak_bytes: u64,
    pub global_hard_limit_bytes: u64,
    pub global_soft_limit_bytes: u64,
    pub total_violations: u64,
    pub subsystems: Vec<SubsystemBudgetReport>,
}

impl MemoryBudgetManager {
    pub fn new(config: BudgetConfig, metrics: &hg_performance::Registry) -> EngineResult<Self>;
    pub fn attach_event_bus(&self, events: Arc<EventBus>);
    pub fn register_subsystem(&self, id: SubsystemId, limit: SubsystemBudgetLimit) -> EngineResult<()>;
    pub fn try_reserve(&self, id: SubsystemId, bytes: u64) -> EngineResult<OwnedBudgetToken>;
    pub fn try_reserve_raw(&self, id: SubsystemId, bytes: u64) -> EngineResult<()>; // For ResourceStore
    pub fn release_raw(&self, id: SubsystemId, bytes: u64);
    pub fn report(&self) -> MemoryBudgetReport;
}
```

## 5. Integration with `hg-performance`

Exports live gauges and counters onto the engine-owned `hg_performance::Registry`:
- `hg.core.memory.global_used_bytes` (Gauge)
- `hg.core.memory.global_peak_bytes` (Gauge)
- `hg.core.memory.violations` (Sum)
- `hg.core.memory.subsystem_used_bytes{subsystem="<id>"}` (Gauge)

## 6. Design Honesty Note

This system tracks **engine-managed logical allocations** (resources, buffers, caches, queues registered with the budget manager). It intentionally does **not** override `#[global_allocator]` in Phase 2, keeping the crate safe (`#![forbid(unsafe_code)]`), fast, and free of allocator-reentrancy risks. OS-level RSS/private-bytes tracking continues to live in `hg-native-bin` / `hg-hardware` when needed.
