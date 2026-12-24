//! Controlled script event bridge built directly on `hg_mod_engine::ModEventDispatcher`.
//!
//! Reuses Phase 10's bounded queue, deterministic priority ordering, recursion protection,
//! cancellation semantics, and error isolation instead of duplicating an event bus.

use std::collections::BTreeMap;

use hg_mod_engine::{EventDisposition, EventSubscriptionId, ModEvent, ModEventDispatcher, ModId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{ScriptError, ScriptResult};
use crate::script::ScriptId;

/// Strongly typed event payload delivered across the `hg_script_v1` boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum ScriptEvent {
    /// Emitted when a script becomes active.
    ScriptActivated {
        /// Newly activated script ID.
        script_id: ScriptId,
    },
    /// Periodic simulation tick event.
    Tick {
        /// Monotonic simulation tick index.
        tick: u64,
    },
    /// Controlled custom gameplay event.
    Custom {
        /// Topic name.
        topic: String,
        /// Bounded UTF-8 JSON payload.
        payload: String,
    },
    /// Forwarded lifecycle event from the game/mod host.
    HostNotice {
        /// Normalized notice topic.
        topic: String,
    },
    /// Emitted right before a script begins unloading.
    ScriptUnloading {
        /// Unloading script ID.
        script_id: ScriptId,
    },
}

impl ScriptEvent {
    /// Topic string matched against subscriptions.
    pub fn topic(&self) -> &str {
        match self {
            Self::ScriptActivated { .. } => "script.activated",
            Self::Tick { .. } => "game.tick",
            Self::Custom { topic, .. } => topic.as_str(),
            Self::HostNotice { topic } => topic.as_str(),
            Self::ScriptUnloading { .. } => "script.unloading",
        }
    }

    /// Compact numeric code passed to the optional WASM `hg_script_on_event(i32)` export.
    pub const fn abi_code(&self) -> i32 {
        match self {
            Self::ScriptActivated { .. } => 1,
            Self::Tick { .. } => 2,
            Self::Custom { .. } => 3,
            Self::HostNotice { .. } => 4,
            Self::ScriptUnloading { .. } => 5,
        }
    }

    /// Converts a Phase 10 [`ModEvent`] into a bounded [`ScriptEvent`].
    pub fn from_mod_event(ev: &ModEvent) -> Self {
        match ev {
            ModEvent::Tick { tick } => Self::Tick { tick: *tick },
            ModEvent::Custom { name, payload } => Self::Custom {
                topic: name.clone(),
                payload: payload.clone(),
            },
            other => Self::HostNotice {
                topic: other.topic().to_owned(),
            },
        }
    }

    fn to_mod_event(&self) -> ModEvent {
        match self {
            Self::Tick { tick } => ModEvent::Tick { tick: *tick },
            Self::Custom { topic, payload } => ModEvent::Custom {
                name: topic.clone(),
                payload: payload.clone(),
            },
            other => ModEvent::Custom {
                name: other.topic().to_owned(),
                payload: String::new(),
            },
        }
    }
}

/// Summary of one bounded script event dispatch cycle.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScriptDispatchReport {
    /// Number of subscriber callbacks invoked.
    pub delivered: usize,
    /// Per-script errors isolated so siblings continued executing.
    pub errors: Vec<(ScriptId, String)>,
    /// Whether an authorized subscriber cancelled further propagation.
    pub cancelled: bool,
}

/// Derives a collision-resistant, valid synthetic `ModId` key for `ModEventDispatcher`.
fn dispatcher_owner_key(script_id: &ScriptId) -> ModId {
    let mut hasher = Sha256::new();
    hasher.update(b"hg-script-owner\0");
    hasher.update(script_id.as_str().as_bytes());
    let digest = hex::encode(hasher.finalize());
    let key = format!("sc_{}", &digest[..24]);
    ModId::parse(&key).unwrap_or_else(|_| unreachable!("synthetic sc_<hex> is always valid ModId"))
}

/// Thin script-scoped adapter over [`ModEventDispatcher`].
#[derive(Debug)]
pub struct ScriptEventBridge {
    inner: ModEventDispatcher,
    sub_owners: BTreeMap<EventSubscriptionId, ScriptId>,
    total_dispatched: u64,
}

impl ScriptEventBridge {
    /// Creates a new bridge enforcing `queue_capacity` and `max_recursion`.
    pub fn new(queue_capacity: usize, max_recursion: usize) -> Self {
        Self {
            inner: ModEventDispatcher::new(queue_capacity, max_recursion),
            sub_owners: BTreeMap::new(),
            total_dispatched: 0,
        }
    }

    /// Registers an event subscription owned by `script_id`.
    pub fn subscribe(
        &mut self,
        script_id: ScriptId,
        topic: impl Into<String>,
        priority: i32,
        can_cancel: bool,
    ) -> EventSubscriptionId {
        let owner_key = dispatcher_owner_key(&script_id);
        let id = self.inner.subscribe(owner_key, topic, priority, can_cancel);
        self.sub_owners.insert(id, script_id);
        id
    }

    /// Removes one subscription if owned by `script_id`.
    pub fn unsubscribe(&mut self, script_id: &ScriptId, id: EventSubscriptionId) -> bool {
        if self.sub_owners.get(&id) != Some(script_id) {
            return false;
        }
        let owner_key = dispatcher_owner_key(script_id);
        let removed = self.inner.unsubscribe(&owner_key, id);
        if removed {
            self.sub_owners.remove(&id);
        }
        removed
    }

    /// Removes every subscription owned by `script_id` (called on unload/reload/failure).
    pub fn remove_script(&mut self, script_id: &ScriptId) -> usize {
        let owner_key = dispatcher_owner_key(script_id);
        let removed = self.inner.remove_owner(&owner_key);
        self.sub_owners.retain(|_, owner| owner != script_id);
        removed
    }

    /// Enqueues an event onto the bounded underlying queue.
    pub fn enqueue(&mut self, event: &ScriptEvent) -> ScriptResult<()> {
        self.inner
            .enqueue(event.to_mod_event())
            .map_err(|e| ScriptError::EventError(e.to_string()))
    }

    /// Pops the next queued event as a [`ScriptEvent`].
    pub fn pop_next(&mut self) -> Option<ScriptEvent> {
        self.inner
            .pop_next()
            .map(|ev| ScriptEvent::from_mod_event(&ev))
    }

    /// Current bounded queue depth.
    pub fn queue_len(&self) -> usize {
        self.inner.queue_len()
    }

    /// Total active script subscriptions.
    pub fn subscription_count(&self) -> usize {
        self.sub_owners.len()
    }

    /// Number of active subscriptions belonging to `script_id`.
    pub fn subscription_count_for(&self, script_id: &ScriptId) -> usize {
        self.sub_owners.values().filter(|o| *o == script_id).count()
    }

    /// Total events dispatched since creation.
    pub const fn total_dispatched(&self) -> u64 {
        self.total_dispatched
    }

    /// Dispatches `event` across matching subscribers with recursion guard and error isolation.
    pub fn dispatch_immediate<F>(
        &mut self,
        event: &ScriptEvent,
        mut handler: F,
    ) -> ScriptResult<ScriptDispatchReport>
    where
        F: FnMut(&ScriptId, bool, &ScriptEvent) -> ScriptResult<EventDisposition>,
    {
        let mod_ev = event.to_mod_event();
        let owners = &self.sub_owners;
        let report = self
            .inner
            .dispatch_immediate(&mod_ev, |sub, _| {
                let Some(script_id) = owners.get(&sub.id) else {
                    return Ok(EventDisposition::Continue);
                };
                handler(script_id, sub.can_cancel, event)
                    .map_err(|e| hg_mod_engine::ModError::EventError(e.to_string()))
            })
            .map_err(|e| ScriptError::EventError(e.to_string()))?;
        self.total_dispatched = self
            .total_dispatched
            .saturating_add(report.delivered as u64);
        let mut mapped_errors = Vec::with_capacity(report.errors.len());
        // Map back from synthetic ModId to ScriptId cleanly by matching dispatcher order.
        let matching = self.inner.matching_subscriptions(mod_ev.topic());
        for (err_owner, msg) in report.errors {
            let sid = matching
                .iter()
                .find(|s| s.owner == err_owner)
                .and_then(|s| owners.get(&s.id))
                .cloned()
                .unwrap_or_else(|| ScriptId::parse("unknown").unwrap_or_else(|_| unreachable!()));
            mapped_errors.push((sid, msg));
        }
        Ok(ScriptDispatchReport {
            delivered: report.delivered,
            errors: mapped_errors,
            cancelled: report.cancelled,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recursion_guard_rejects_excessive_nesting() {
        let mut bridge = ScriptEventBridge::new(4, 2);
        assert!(bridge.inner.enter_dispatch().is_ok());
        assert!(bridge.inner.enter_dispatch().is_ok());
        assert!(bridge.inner.enter_dispatch().is_err());
        bridge.inner.leave_dispatch();
        bridge.inner.leave_dispatch();
        assert!(bridge.inner.enter_dispatch().is_ok());
    }
}
