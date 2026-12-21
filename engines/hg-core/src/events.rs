//! Typed, bounded, pull-based publish/subscribe event bus.
//!
//! Implements the design in `docs/architecture/phase-2/EVENT_BUS.md`:
//! - Strongly typed channels keyed by [`TypeId`] with zero `unsafe` code.
//! - Queue-per-subscriber rings (`VecDeque<Arc<T>>`) eliminating callback re-entrancy deadlocks.
//! - Atomic all-or-nothing [`OverflowPolicy::RejectNewest`] and evicting [`OverflowPolicy::DropOldest`].
//! - Automatic lazy subscription cleanup when an [`EventReader`] is dropped (`Arc::weak_count() == 0`).
//! - Reusable [`EventReader::drain_into`] buffer to avoid per-frame allocations.
//! - Lock-free `AtomicU64` counters for [`EventBusStats`].

use std::any::{type_name, Any, TypeId};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};

use serde::{Deserialize, Serialize};

use crate::error::{EngineError, EngineResult};

/// Default bounded capacity per subscriber queue.
pub const DEFAULT_EVENT_CHANNEL_CAPACITY: usize = 256;

/// Marker trait for strongly typed events transmitted across [`EventBus`].
pub trait EngineEvent: Send + Sync + 'static {}

impl<T: Send + Sync + 'static> EngineEvent for T {}

/// Unique identifier for a subscription created on an [`EventBus`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SubscriptionId(u64);

impl SubscriptionId {
    /// Returns the raw numeric identifier.
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Behavior when a subscriber's bounded queue reaches capacity during [`EventBus::publish`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OverflowPolicy {
    /// Reject the publish atomically with [`EngineError::EventQueueFull`] if any subscriber is full.
    RejectNewest,
    /// Evict the oldest unread event for the full subscriber and increment dropped counters.
    #[default]
    DropOldest,
}

/// Delivery outcome returned by [`EventBus::publish`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishReport {
    /// Number of active subscribers that received the event.
    pub delivered: usize,
    /// Number of oldest unread events evicted under [`OverflowPolicy::DropOldest`].
    pub dropped: usize,
    /// Number of dead (dropped-reader) subscriptions pruned during this publish.
    pub pruned_subscribers: usize,
}

/// Snapshot of cumulative [`EventBus`] statistics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventBusStats {
    /// Number of typed channels currently registered.
    pub registered_types: usize,
    /// Number of live (non-dropped) subscriptions across all channels.
    pub active_subscriptions: usize,
    /// Total publish calls attempted.
    pub total_published: u64,
    /// Total event deliveries enqueued into subscriber queues.
    pub total_delivered: u64,
    /// Total unread events evicted under [`OverflowPolicy::DropOldest`].
    pub total_dropped: u64,
    /// Total publish calls rejected under [`OverflowPolicy::RejectNewest`].
    pub total_rejected: u64,
}

#[derive(Default)]
struct EventBusCounters {
    next_sub_id: AtomicU64,
    total_published: AtomicU64,
    total_delivered: AtomicU64,
    total_dropped: AtomicU64,
    total_rejected: AtomicU64,
}

impl EventBusCounters {
    fn next_id(&self) -> SubscriptionId {
        // Reserve 0 unused by starting at 1.
        SubscriptionId(self.next_sub_id.fetch_add(1, Ordering::Relaxed) + 1)
    }
}

struct SubscriberQueue<T: EngineEvent> {
    items: VecDeque<Arc<T>>,
    capacity: usize,
    dropped: u64,
}

impl<T: EngineEvent> SubscriberQueue<T> {
    fn new(capacity: usize) -> Self {
        Self {
            items: VecDeque::with_capacity(capacity.min(64)),
            capacity,
            dropped: 0,
        }
    }
}

struct SubscriberEntry<T: EngineEvent> {
    id: SubscriptionId,
    queue: Arc<Mutex<SubscriberQueue<T>>>,
}

struct EventChannelInner<T: EngineEvent> {
    capacity: usize,
    policy: OverflowPolicy,
    subscribers: Vec<SubscriberEntry<T>>,
}

struct EventChannel<T: EngineEvent> {
    inner: Mutex<EventChannelInner<T>>,
}

impl<T: EngineEvent> EventChannel<T> {
    fn new(capacity: usize, policy: OverflowPolicy) -> Self {
        Self {
            inner: Mutex::new(EventChannelInner {
                capacity,
                policy,
                subscribers: Vec::new(),
            }),
        }
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, EventChannelInner<T>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn subscribe(&self, id: SubscriptionId) -> EventReader<T> {
        let mut inner = self.lock_inner();
        let queue = Arc::new(Mutex::new(SubscriberQueue::new(inner.capacity)));
        let weak = Arc::downgrade(&queue);
        inner.subscribers.push(SubscriberEntry { id, queue });
        EventReader {
            id,
            bus_channel: weak,
        }
    }

    fn publish(&self, event: T, counters: &EventBusCounters) -> EngineResult<PublishReport> {
        let payload = Arc::new(event);
        let mut inner = self.lock_inner();
        let capacity = inner.capacity;
        let policy = inner.policy;

        // Lazily prune dead subscriptions whose EventReader has been dropped.
        let before = inner.subscribers.len();
        inner
            .subscribers
            .retain(|entry| Arc::weak_count(&entry.queue) > 0);
        let pruned_subscribers = before - inner.subscribers.len();

        counters.total_published.fetch_add(1, Ordering::Relaxed);

        if policy == OverflowPolicy::RejectNewest {
            // Check every live subscriber before pushing to any subscriber (all-or-nothing).
            for entry in &inner.subscribers {
                let q = entry.queue.lock().unwrap_or_else(|e| e.into_inner());
                if q.items.len() >= q.capacity {
                    counters.total_rejected.fetch_add(1, Ordering::Relaxed);
                    return Err(EngineError::EventQueueFull { capacity });
                }
            }
        }

        let mut delivered = 0usize;
        let mut dropped = 0usize;
        for entry in &inner.subscribers {
            let mut q = entry.queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.items.len() >= q.capacity {
                // Only reachable under DropOldest.
                if q.items.pop_front().is_some() {
                    q.dropped = q.dropped.saturating_add(1);
                    dropped += 1;
                }
            }
            q.items.push_back(Arc::clone(&payload));
            delivered += 1;
        }

        counters
            .total_delivered
            .fetch_add(delivered as u64, Ordering::Relaxed);
        counters
            .total_dropped
            .fetch_add(dropped as u64, Ordering::Relaxed);

        Ok(PublishReport {
            delivered,
            dropped,
            pruned_subscribers,
        })
    }

    fn unsubscribe(&self, id: SubscriptionId) -> bool {
        let mut inner = self.lock_inner();
        let before = inner.subscribers.len();
        inner.subscribers.retain(|entry| entry.id != id);
        inner.subscribers.len() < before
    }
}

trait AnyChannel: Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn active_subscriptions(&self) -> usize;
}

impl<T: EngineEvent> AnyChannel for EventChannel<T> {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn active_subscriptions(&self) -> usize {
        let mut inner = self.lock_inner();
        inner
            .subscribers
            .retain(|entry| Arc::weak_count(&entry.queue) > 0);
        inner.subscribers.len()
    }
}

/// Pull-based handle for consuming events of type `T` from an [`EventBus`].
///
/// Dropping this reader automatically disconnects the subscription; the channel prunes
/// its slot lazily on the next `publish()` or `stats()` call.
pub struct EventReader<T: EngineEvent> {
    id: SubscriptionId,
    bus_channel: Weak<Mutex<SubscriberQueue<T>>>,
}

impl<T: EngineEvent> EventReader<T> {
    /// Returns the subscription ID associated with this reader.
    pub fn id(&self) -> SubscriptionId {
        self.id
    }

    /// Returns `true` if the backing channel subscription is still connected.
    pub fn is_connected(&self) -> bool {
        self.bus_channel.upgrade().is_some()
    }

    /// Attempts to pop the oldest unread event in FIFO order without blocking.
    pub fn try_recv(&self) -> Option<Arc<T>> {
        let queue = self.bus_channel.upgrade()?;
        let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
        q.items.pop_front()
    }

    /// Drains all currently queued events into `out` in FIFO order, reusing its allocation.
    pub fn drain_into(&self, out: &mut Vec<Arc<T>>) {
        let Some(queue) = self.bus_channel.upgrade() else {
            return;
        };
        let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
        out.reserve(q.items.len());
        while let Some(item) = q.items.pop_front() {
            out.push(item);
        }
    }

    /// Returns the number of unread events currently buffered for this subscriber.
    pub fn len(&self) -> usize {
        let Some(queue) = self.bus_channel.upgrade() else {
            return 0;
        };
        let len = queue.lock().unwrap_or_else(|e| e.into_inner()).items.len();
        len
    }

    /// Returns `true` if there are no buffered events (or the reader was disconnected).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns the total number of events evicted for this subscriber under `DropOldest`.
    pub fn dropped_count(&self) -> u64 {
        let Some(queue) = self.bus_channel.upgrade() else {
            return 0;
        };
        let dropped = queue.lock().unwrap_or_else(|e| e.into_inner()).dropped;
        dropped
    }
}

/// Thread-safe, typed, bounded publish/subscribe event bus.
pub struct EventBus {
    channels: RwLock<HashMap<TypeId, Box<dyn AnyChannel>>>,
    default_capacity: usize,
    default_policy: OverflowPolicy,
    counters: EventBusCounters,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(DEFAULT_EVENT_CHANNEL_CAPACITY, OverflowPolicy::DropOldest)
    }
}

impl EventBus {
    /// Creates a new event bus with default per-subscriber capacity and overflow policy.
    ///
    /// Note: if `default_capacity == 0`, it is clamped up to `1` so channels are always usable.
    /// Use [`Self::try_new`] when strict validation is required.
    pub fn new(default_capacity: usize, default_policy: OverflowPolicy) -> Self {
        Self {
            channels: RwLock::new(HashMap::new()),
            default_capacity: default_capacity.max(1),
            default_policy,
            counters: EventBusCounters::default(),
        }
    }

    /// Creates a new event bus, returning [`EngineError::InvalidEventCapacity`] when
    /// `default_capacity == 0`.
    pub fn try_new(default_capacity: usize, default_policy: OverflowPolicy) -> EngineResult<Self> {
        if default_capacity == 0 {
            return Err(EngineError::InvalidEventCapacity);
        }
        Ok(Self::new(default_capacity, default_policy))
    }

    /// Explicitly configures a typed channel before it is created via `subscribe` or `publish`.
    pub fn register_type<T: EngineEvent>(
        &self,
        capacity: usize,
        policy: OverflowPolicy,
    ) -> EngineResult<()> {
        if capacity == 0 {
            return Err(EngineError::InvalidEventCapacity);
        }
        let type_id = TypeId::of::<T>();
        let mut map = self.channels.write().unwrap_or_else(|e| e.into_inner());
        if map.contains_key(&type_id) {
            return Err(EngineError::EventTypeAlreadyRegistered {
                type_name: type_name::<T>(),
            });
        }
        map.insert(type_id, Box::new(EventChannel::<T>::new(capacity, policy)));
        Ok(())
    }

    /// Subscribes to events of type `T`, lazily creating the channel with defaults if needed.
    pub fn subscribe<T: EngineEvent>(&self) -> EventReader<T> {
        let sub_id = self.counters.next_id();
        let type_id = TypeId::of::<T>();
        {
            let map = self.channels.read().unwrap_or_else(|e| e.into_inner());
            if let Some(ch) = map
                .get(&type_id)
                .and_then(|c| c.as_any().downcast_ref::<EventChannel<T>>())
            {
                return ch.subscribe(sub_id);
            }
        }
        let mut map = self.channels.write().unwrap_or_else(|e| e.into_inner());
        let entry = map.entry(type_id).or_insert_with(|| {
            Box::new(EventChannel::<T>::new(
                self.default_capacity,
                self.default_policy,
            ))
        });
        entry
            .as_any()
            .downcast_ref::<EventChannel<T>>()
            .expect("channel type matches TypeId")
            .subscribe(sub_id)
    }

    /// Publishes an event to all live subscribers of type `T`.
    ///
    /// Lazily creates the channel with defaults if `T` has not been registered yet.
    pub fn publish<T: EngineEvent>(&self, event: T) -> EngineResult<PublishReport> {
        let type_id = TypeId::of::<T>();
        {
            let map = self.channels.read().unwrap_or_else(|e| e.into_inner());
            if let Some(ch) = map
                .get(&type_id)
                .and_then(|c| c.as_any().downcast_ref::<EventChannel<T>>())
            {
                return ch.publish(event, &self.counters);
            }
        }
        let mut map = self.channels.write().unwrap_or_else(|e| e.into_inner());
        let entry = map.entry(type_id).or_insert_with(|| {
            Box::new(EventChannel::<T>::new(
                self.default_capacity,
                self.default_policy,
            ))
        });
        entry
            .as_any()
            .downcast_ref::<EventChannel<T>>()
            .expect("channel type matches TypeId")
            .publish(event, &self.counters)
    }

    /// Explicitly removes a subscription by ID. Returns `true` if a live slot was removed.
    pub fn unsubscribe<T: EngineEvent>(&self, id: SubscriptionId) -> bool {
        let map = self.channels.read().unwrap_or_else(|e| e.into_inner());
        map.get(&TypeId::of::<T>())
            .and_then(|c| c.as_any().downcast_ref::<EventChannel<T>>())
            .map(|ch| ch.unsubscribe(id))
            .unwrap_or(false)
    }

    /// Returns a snapshot of current event bus counters and live subscription counts.
    pub fn stats(&self) -> EventBusStats {
        let map = self.channels.read().unwrap_or_else(|e| e.into_inner());
        let active_subscriptions = map.values().map(|c| c.active_subscriptions()).sum();
        EventBusStats {
            registered_types: map.len(),
            active_subscriptions,
            total_published: self.counters.total_published.load(Ordering::Relaxed),
            total_delivered: self.counters.total_delivered.load(Ordering::Relaxed),
            total_dropped: self.counters.total_dropped.load(Ordering::Relaxed),
            total_rejected: self.counters.total_rejected.load(Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[derive(Debug, PartialEq, Eq)]
    struct EventA(u32);

    #[derive(Debug, PartialEq, Eq)]
    struct EventB(&'static str);

    #[test]
    fn typed_isolation_and_multi_subscriber_fifo_order() {
        let bus = EventBus::default();
        let r1 = bus.subscribe::<EventA>();
        let r2 = bus.subscribe::<EventA>();
        let rb = bus.subscribe::<EventB>();

        for i in 1..=3 {
            let report = bus.publish(EventA(i)).unwrap();
            assert_eq!(report.delivered, 2);
            assert_eq!(report.dropped, 0);
        }
        bus.publish(EventB("hello")).unwrap();

        let mut buf = Vec::new();
        r1.drain_into(&mut buf);
        assert_eq!(buf.iter().map(|e| e.0).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert!(r1.is_empty());

        // r2 independently received the same FIFO stream.
        assert_eq!(r2.try_recv().unwrap().0, 1);
        assert_eq!(r2.try_recv().unwrap().0, 2);
        assert_eq!(r2.try_recv().unwrap().0, 3);
        assert!(r2.try_recv().is_none());

        // EventB isolated from EventA.
        assert_eq!(rb.try_recv().unwrap().0, "hello");
        assert!(rb.try_recv().is_none());

        let stats = bus.stats();
        assert_eq!(stats.registered_types, 2);
        assert_eq!(stats.active_subscriptions, 3);
        assert_eq!(stats.total_published, 4);
        assert_eq!(stats.total_delivered, 7);
    }

    #[test]
    fn drop_oldest_policy_bounds_queue_and_tracks_drops() {
        let bus = EventBus::new(2, OverflowPolicy::DropOldest);
        let reader = bus.subscribe::<EventA>();

        bus.publish(EventA(1)).unwrap();
        bus.publish(EventA(2)).unwrap();
        let rep = bus.publish(EventA(3)).unwrap();
        assert_eq!(rep.delivered, 1);
        assert_eq!(rep.dropped, 1);
        assert_eq!(reader.dropped_count(), 1);
        assert_eq!(reader.len(), 2);
        assert_eq!(reader.try_recv().unwrap().0, 2);
        assert_eq!(reader.try_recv().unwrap().0, 3);
        assert_eq!(bus.stats().total_dropped, 1);
    }

    #[test]
    fn reject_newest_is_atomic_across_multiple_subscribers() {
        let bus = EventBus::new(2, OverflowPolicy::RejectNewest);
        let r_fast = bus.subscribe::<EventA>();
        let r_slow = bus.subscribe::<EventA>();

        bus.publish(EventA(1)).unwrap();
        // Fast drains 1; slow remains at 1.
        assert_eq!(r_fast.try_recv().unwrap().0, 1);
        bus.publish(EventA(2)).unwrap();
        // Now r_fast has len 1, r_slow has len 2 (FULL).
        let err = bus.publish(EventA(3)).unwrap_err();
        assert_eq!(err, EngineError::EventQueueFull { capacity: 2 });

        // Because RejectNewest is all-or-nothing, r_fast did NOT receive EventA(3).
        assert_eq!(r_fast.len(), 1);
        assert_eq!(r_fast.try_recv().unwrap().0, 2);
        assert!(r_fast.try_recv().is_none());
        assert_eq!(r_slow.len(), 2);
        assert_eq!(bus.stats().total_rejected, 1);
    }

    #[test]
    fn register_type_validates_capacity_and_rejects_duplicate_or_late_registration() {
        let bus = EventBus::default();
        assert_eq!(
            EventBus::try_new(0, OverflowPolicy::DropOldest).err(),
            Some(EngineError::InvalidEventCapacity)
        );
        assert_eq!(
            bus.register_type::<EventA>(0, OverflowPolicy::DropOldest),
            Err(EngineError::InvalidEventCapacity)
        );

        bus.register_type::<EventA>(4, OverflowPolicy::RejectNewest)
            .unwrap();
        assert!(matches!(
            bus.register_type::<EventA>(8, OverflowPolicy::DropOldest),
            Err(EngineError::EventTypeAlreadyRegistered { .. })
        ));

        // Implicit creation via subscribe blocks later register_type.
        let _r = bus.subscribe::<EventB>();
        assert!(matches!(
            bus.register_type::<EventB>(8, OverflowPolicy::DropOldest),
            Err(EngineError::EventTypeAlreadyRegistered { .. })
        ));
    }

    #[test]
    fn dropped_reader_prunes_lazily_and_unsubscribe_disconnects() {
        let bus = EventBus::default();
        let r1 = bus.subscribe::<EventA>();
        let r2 = bus.subscribe::<EventA>();
        let r2_id = r2.id();
        drop(r1);

        let rep = bus.publish(EventA(10)).unwrap();
        assert_eq!(rep.pruned_subscribers, 1);
        assert_eq!(rep.delivered, 1);
        assert_eq!(bus.stats().active_subscriptions, 1);

        assert!(bus.unsubscribe::<EventA>(r2_id));
        assert!(!bus.unsubscribe::<EventA>(r2_id));
        assert!(!r2.is_connected());
        assert!(r2.try_recv().is_none());
        assert_eq!(bus.stats().active_subscriptions, 0);
    }

    #[test]
    fn concurrent_multi_producer_publish_preserves_total_count() {
        let bus = Arc::new(EventBus::new(1024, OverflowPolicy::RejectNewest));
        let reader = bus.subscribe::<EventA>();

        let handles: Vec<_> = (0..4)
            .map(|t| {
                let bus = Arc::clone(&bus);
                thread::spawn(move || {
                    for i in 0..100 {
                        bus.publish(EventA(t * 1000 + i)).unwrap();
                    }
                })
            })
            .collect();

        for h in handles {
            h.join().unwrap();
        }

        let mut received = Vec::new();
        reader.drain_into(&mut received);
        assert_eq!(received.len(), 400);
        assert_eq!(bus.stats().total_published, 400);
        assert_eq!(bus.stats().total_delivered, 400);
    }

    #[test]
    fn drain_into_reuses_buffer_and_reentrant_publish_never_deadlocks() {
        let bus = EventBus::default();
        let r1 = bus.subscribe::<EventA>();
        let r2 = bus.subscribe::<EventB>();

        bus.publish(EventA(7)).unwrap();
        let mut buf = Vec::with_capacity(8);
        let cap_before = buf.capacity();
        r1.drain_into(&mut buf);
        assert_eq!(buf.len(), 1);
        assert_eq!(buf.capacity(), cap_before);

        // Publishing from inside consumer loop does not hold any EventBus lock.
        for ev in buf.drain(..) {
            if ev.0 == 7 {
                bus.publish(EventB("follow_up")).unwrap();
            }
        }
        assert_eq!(r2.try_recv().unwrap().0, "follow_up");
    }
}
