# Phase 2.0 — Typed Event Bus Design (`hg_core::events`)

## 1. Purpose

Provides strongly typed, bounded, ordered, thread-safe publish/subscribe communication between subsystems without global state, stringly-typed message bags, unbounded queues, or `unsafe` code.

## 2. Core Type Model

```rust
/// Marker trait for typed engine events.
pub trait EngineEvent: Send + Sync + 'static {}
impl<T: Send + Sync + 'static> EngineEvent for T {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SubscriptionId(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OverflowPolicy {
    /// Reject new publish with `EngineError::EventQueueFull`.
    RejectNewest,
    /// Evict oldest unread event for that subscriber and increment dropped counter.
    DropOldest,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventBusStats {
    pub registered_types: usize,
    pub active_subscriptions: usize,
    pub total_published: u64,
    pub total_delivered: u64,
    pub total_dropped: u64,
    pub total_rejected: u64,
}
```

## 3. Queue-Per-Subscriber Architecture (Zero Callback Re-entrancy Deadlocks)

Rather than invoking arbitrary closures synchronously inside `publish()` (which causes lock-inversion deadlocks, stack overflows on cascading events, and mid-frame mutation bugs), `hg-core` uses **pull-based typed subscriber rings**:

```mermaid
flowchart LR
    pub["publish(event: T)"] --> ch["EventChannel<T> (Mutex<Vec<SubscriberRing<T>>>)"]
    ch --> s1["Subscriber 1: VecDeque<Arc<T>> (cap N)"]
    ch --> s2["Subscriber 2: VecDeque<Arc<T>> (cap N)"]
    s1 --> r1["EventReader<T>::drain()"]
    s2 --> r2["EventReader<T>::drain()"]
```

### Why `Arc<T>`?
- Publishing to `M` subscribers clones only an `Arc<T>` pointer (`O(M)` atomic increments), avoiding `M` deep clones of event payloads.
- For single-subscriber channels, an optimization can skip `Arc` in the future if benchmarks justify it; `Arc<T>` is completely safe and predictable.

### Public API

```rust
pub struct EventBus {
    channels: RwLock<HashMap<TypeId, Box<dyn AnyChannel>>>,
    default_capacity: usize,        // e.g., 256 (configurable, bounded)
    default_policy: OverflowPolicy, // default: DropOldest for telemetry, RejectNewest for critical
    stats: EventBusCounters,        // AtomicU64 counters (zero lock on read)
}

impl EventBus {
    pub fn new(default_capacity: usize, default_policy: OverflowPolicy) -> Self;
    pub fn register_type<T: EngineEvent>(&self, capacity: usize, policy: OverflowPolicy) -> EngineResult<()>;
    pub fn subscribe<T: EngineEvent>(&self) -> EventReader<T>;
    pub fn publish<T: EngineEvent>(&self, event: T) -> EngineResult<PublishReport>;
    pub fn unsubscribe<T: EngineEvent>(&self, id: SubscriptionId) -> bool;
    pub fn stats(&self) -> EventBusStats;
}

pub struct EventReader<T: EngineEvent> {
    id: SubscriptionId,
    bus_channel: Weak<Mutex<SubscriberQueue<T>>>, // Dropping EventReader automatically disconnects!
}

impl<T: EngineEvent> EventReader<T> {
    pub fn id(&self) -> SubscriptionId;
    pub fn try_recv(&self) -> Option<Arc<T>>;
    pub fn drain_into(&self, out: &mut Vec<Arc<T>>); // Reusable buffer => zero per-frame alloc!
    pub fn dropped_count(&self) -> u64;
}
```

## 4. Ordering, Lifecycle & Error Guarantees

1. **FIFO ordering per `(EventType, Subscription)`:** Every subscriber sees published events of type `T` in the exact order `publish()` serialized them.
2. **Automatic subscription cleanup:** `EventChannel<T>` owns `Arc<Mutex<SubscriberQueue<T>>>` and `EventReader<T>` holds a `Weak` reference. Dropping the reader drops `weak_count()` to `0`, so its slot is pruned lazily on the next `publish()` or explicitly via `unsubscribe()`, preventing memory leaks from dead subscribers.
3. **Bounded memory & registration ordering:** Every subscriber ring has a strict `capacity >= 1` (validated in config). Calling `register_type::<T>()` after a channel for `T` was already implicitly created via `subscribe()` or `publish()` returns `Err(EngineError::...)`.
4. **No panics in `publish()` & atomic `RejectNewest`:** Under `RejectNewest`, `publish()` checks capacity across all active subscribers while holding the channel lock before pushing to any subscriber (all-or-nothing), returning `Err(EngineError::EventQueueFull)` so subscribers never observe divergent histories. Poisoned mutexes recover safely with structured error/warning reporting.
5. **No `unsafe` code** and **no lock held across user handlers** (since handlers run in the subscriber's own tick phase after `drain_into()`).
