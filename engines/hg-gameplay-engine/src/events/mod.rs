//! Bounded, deterministic gameplay event queue.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::error::{GameplayError, GameplayResult};
use crate::interaction::InteractionKind;
use crate::inventory::InventoryId;
use crate::player::PlayerId;

/// Strongly typed gameplay events routed to systems and the Phase 11 scripting bridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "event_type")]
pub enum GameplayEvent {
    /// Emitted once per fixed simulation tick.
    Tick {
        /// Monotonic simulation tick.
        tick: u64,
    },
    /// Emitted when a game rule changes.
    RuleUpdated {
        /// Updated rule key.
        key: String,
    },
    /// Emitted when a player performs a validated interaction.
    InteractionPerformed {
        /// Acting player.
        actor: PlayerId,
        /// Interaction category.
        kind: InteractionKind,
    },
    /// Emitted when an inventory transaction commits.
    InventoryChanged {
        /// Mutated inventory.
        inventory_id: InventoryId,
        /// New inventory version.
        version: u64,
    },
    /// Generic custom gameplay event with bounded topic & payload.
    Custom {
        /// Event topic string.
        topic: String,
        /// Bounded UTF-8 JSON payload.
        payload: String,
    },
}

impl GameplayEvent {
    /// Stable topic string used by script subscriptions.
    pub fn topic(&self) -> &str {
        match self {
            Self::Tick { .. } => "gameplay.tick",
            Self::RuleUpdated { .. } => "gameplay.rule_updated",
            Self::InteractionPerformed { .. } => "gameplay.interaction",
            Self::InventoryChanged { .. } => "gameplay.inventory_changed",
            Self::Custom { topic, .. } => topic.as_str(),
        }
    }
}

/// Bounded FIFO event queue with explicit overflow backpressure.
#[derive(Debug)]
pub struct GameplayEventQueue {
    capacity: usize,
    queue: VecDeque<GameplayEvent>,
    dropped_count: u64,
}

impl GameplayEventQueue {
    /// Creates a bounded queue enforcing `capacity`.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            queue: VecDeque::with_capacity(capacity.min(256)),
            dropped_count: 0,
        }
    }

    /// Enqueues an event, failing closed with [`GameplayError::QueueFull`] on overflow.
    pub fn push(&mut self, event: GameplayEvent) -> GameplayResult<()> {
        if self.queue.len() >= self.capacity {
            self.dropped_count = self.dropped_count.saturating_add(1);
            return Err(GameplayError::QueueFull {
                queue: "gameplay_events",
                capacity: self.capacity,
            });
        }
        self.queue.push_back(event);
        Ok(())
    }

    /// Pops the oldest event.
    pub fn pop(&mut self) -> Option<GameplayEvent> {
        self.queue.pop_front()
    }

    /// Drains up to `max` events deterministically.
    pub fn drain_bounded(&mut self, max: usize) -> Vec<GameplayEvent> {
        let mut out = Vec::with_capacity(max.min(self.queue.len()));
        for _ in 0..max {
            let Some(ev) = self.queue.pop_front() else {
                break;
            };
            out.push(ev);
        }
        out
    }

    /// Current queue depth.
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// Returns `true` if empty.
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Total events rejected due to bounded queue overflow.
    pub const fn dropped_count(&self) -> u64 {
        self.dropped_count
    }
}
