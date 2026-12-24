//! Controlled, bounded, error-isolated typed event dispatcher for mods.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::error::{ModError, ModResult};
use crate::identity::ModId;

/// Strongly typed events exposed across the HG Mod API boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum ModEvent {
    /// Emitted once after a mod transitions to `Active`.
    ModInitialized {
        /// Newly active mod ID.
        mod_id: ModId,
    },
    /// Emitted when the game host finishes initializing.
    GameInitialized,
    /// Emitted periodically on fixed simulation ticks.
    Tick {
        /// Monotonic simulation tick index.
        tick: u64,
    },
    /// Emitted when a world opens or closes.
    WorldLifecycle {
        /// Logical world identifier.
        world_name: String,
        /// `true` when loaded, `false` when closing.
        loaded: bool,
    },
    /// Emitted on controlled entity spawn/destroy notifications.
    EntityLifecycle {
        /// World-scoped raw entity ID.
        entity_raw: u64,
        /// `true` when created, `false` when destroyed.
        spawned: bool,
    },
    /// Emitted when a mod-owned resource finishes loading or reloading.
    ResourceLifecycle {
        /// Namespaced logical key.
        key: String,
        /// `true` when reloaded, `false` on initial load.
        reloaded: bool,
    },
    /// Custom namespaced gameplay event carrying bounded UTF-8 JSON text.
    Custom {
        /// Logical event name.
        name: String,
        /// Serialized JSON payload string.
        payload: String,
    },
    /// Emitted right before a mod transitions to `Unloading`.
    ModShutdown {
        /// Mod being shut down.
        mod_id: ModId,
    },
}

impl ModEvent {
    /// Stable event topic string used for subscription filtering.
    pub fn topic(&self) -> &str {
        match self {
            Self::ModInitialized { .. } => "mod.initialized",
            Self::GameInitialized => "game.initialized",
            Self::Tick { .. } => "game.tick",
            Self::WorldLifecycle { .. } => "world.lifecycle",
            Self::EntityLifecycle { .. } => "entity.lifecycle",
            Self::ResourceLifecycle { .. } => "resource.lifecycle",
            Self::Custom { name, .. } => name.as_str(),
            Self::ModShutdown { .. } => "mod.shutdown",
        }
    }
}

/// Unique opaque handle identifying a registered event subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EventSubscriptionId(pub u64);

/// Outcome of a single subscriber callback invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventDisposition {
    /// Continue delivering to remaining subscribers.
    Continue,
    /// Request explicit event cancellation (only honored for cancellable events).
    Cancel,
}

/// Host-owned event subscription record (no dangling closures across unloads).
#[derive(Debug, Clone)]
pub struct EventSubscription {
    /// Subscription handle.
    pub id: EventSubscriptionId,
    /// Owning mod ID (cleaned up automatically when that mod unloads).
    pub owner: ModId,
    /// Subscribed topic string (`"*"` matches all approved topics).
    pub topic: String,
    /// Higher values run first; ties break by ascending [`EventSubscriptionId`].
    pub priority: i32,
    /// Whether this event subscription is allowed to request cancellation.
    pub can_cancel: bool,
}

/// Report summarizing one bounded event dispatch cycle.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DispatchReport {
    /// Total callbacks invoked.
    pub delivered: usize,
    /// Subscribers that errored (isolated so others still ran).
    pub errors: Vec<(ModId, String)>,
    /// Whether the event was cancelled by an authorized subscriber.
    pub cancelled: bool,
}

/// Bounded event queue and deterministic subscription registry.
///
/// Dispatch methods expose a sorted snapshot of matching subscriptions so callers invoke
/// mod callbacks **without holding any internal lock**.
#[derive(Debug)]
pub struct ModEventDispatcher {
    next_id: u64,
    queue_capacity: usize,
    max_recursion: usize,
    current_depth: usize,
    queue: VecDeque<ModEvent>,
    subscriptions: Vec<EventSubscription>,
}

impl ModEventDispatcher {
    /// Creates a new dispatcher enforcing `queue_capacity` and `max_recursion`.
    pub fn new(queue_capacity: usize, max_recursion: usize) -> Self {
        Self {
            next_id: 1,
            queue_capacity: queue_capacity.max(1),
            max_recursion: max_recursion.max(1),
            current_depth: 0,
            queue: VecDeque::with_capacity(queue_capacity.min(256)),
            subscriptions: Vec::new(),
        }
    }

    /// Registers a subscription owned by `owner`.
    pub fn subscribe(
        &mut self,
        owner: ModId,
        topic: impl Into<String>,
        priority: i32,
        can_cancel: bool,
    ) -> EventSubscriptionId {
        let id = EventSubscriptionId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        self.subscriptions.push(EventSubscription {
            id,
            owner,
            topic: topic.into(),
            priority,
            can_cancel,
        });
        // Keep deterministically ordered: highest priority first, then lowest ID.
        self.subscriptions
            .sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
        id
    }

    /// Removes a specific subscription if owned by `owner`.
    pub fn unsubscribe(&mut self, owner: &ModId, id: EventSubscriptionId) -> bool {
        let before = self.subscriptions.len();
        self.subscriptions
            .retain(|s| !(s.id == id && &s.owner == owner));
        self.subscriptions.len() < before
    }

    /// Removes every subscription owned by `owner` (called on mod unload/rollback).
    pub fn remove_owner(&mut self, owner: &ModId) -> usize {
        let before = self.subscriptions.len();
        self.subscriptions.retain(|s| &s.owner != owner);
        before - self.subscriptions.len()
    }

    /// Enqueues an event onto the bounded queue (explicit backpressure on overflow).
    pub fn enqueue(&mut self, event: ModEvent) -> ModResult<()> {
        if self.queue.len() >= self.queue_capacity {
            return Err(ModError::EventError(format!(
                "mod event queue full (capacity {})",
                self.queue_capacity
            )));
        }
        self.queue.push_back(event);
        Ok(())
    }

    /// Pops the next queued event.
    pub fn pop_next(&mut self) -> Option<ModEvent> {
        self.queue.pop_front()
    }

    /// Current bounded queue depth.
    pub fn queue_len(&self) -> usize {
        self.queue.len()
    }

    /// Total active subscriptions.
    pub fn subscription_count(&self) -> usize {
        self.subscriptions.len()
    }

    /// Returns matching subscriptions in deterministic execution order.
    pub fn matching_subscriptions(&self, topic: &str) -> Vec<EventSubscription> {
        self.subscriptions
            .iter()
            .filter(|s| s.topic == "*" || s.topic == topic)
            .cloned()
            .collect()
    }

    /// Enters one recursion level, returning an error if `max_recursion` would be exceeded.
    pub fn enter_dispatch(&mut self) -> ModResult<()> {
        if self.current_depth >= self.max_recursion {
            return Err(ModError::EventError(format!(
                "event recursion depth exceeded limit {}",
                self.max_recursion
            )));
        }
        self.current_depth += 1;
        Ok(())
    }

    /// Exits one recursion level.
    pub fn leave_dispatch(&mut self) {
        self.current_depth = self.current_depth.saturating_sub(1);
    }

    /// Dispatches one event synchronously across matching subscribers using `handler`.
    ///
    /// Enforces recursion guard and isolates subscriber errors so unrelated subscribers
    /// always continue receiving the event.
    pub fn dispatch_immediate<F>(
        &mut self,
        event: &ModEvent,
        mut handler: F,
    ) -> ModResult<DispatchReport>
    where
        F: FnMut(&EventSubscription, &ModEvent) -> ModResult<EventDisposition>,
    {
        self.enter_dispatch()?;
        let subs = self.matching_subscriptions(event.topic());
        let mut report = DispatchReport::default();
        for sub in &subs {
            report.delivered += 1;
            match handler(sub, event) {
                Ok(EventDisposition::Continue) => {}
                Ok(EventDisposition::Cancel) if sub.can_cancel => {
                    report.cancelled = true;
                    break;
                }
                Ok(EventDisposition::Cancel) => {}
                Err(err) => {
                    report.errors.push((sub.owner.clone(), err.to_string()));
                }
            }
        }
        self.leave_dispatch();
        Ok(report)
    }
}
