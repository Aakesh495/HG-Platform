//! Phase 11 scripting integration bridge with strict capability checks and error isolation.
//!
//! Scripts observe gameplay events and may request bounded cancellation without ever receiving
//! direct mutable references to internal engine structures or bypassing gameplay validation.

use hg_scripting_engine::{ScriptEvent, ScriptingEngine};

use crate::events::GameplayEvent;

/// Outcome of forwarding one [`GameplayEvent`] to the scripting engine.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScriptDispatchSummary {
    /// Total callbacks invoked.
    pub delivered: usize,
    /// Number of script callbacks that errored (isolated).
    pub errors: usize,
    /// Whether an authorized script requested cancellation.
    pub cancelled: bool,
}

/// Bounded bridge connecting gameplay events to [`ScriptingEngine`].
#[derive(Debug)]
pub struct GameplayScriptBridge {
    max_events_per_tick: usize,
    callback_errors: u64,
    events_forwarded: u64,
}

impl GameplayScriptBridge {
    /// Creates a new bridge processing at most `max_events_per_tick` events per tick.
    pub fn new(max_events_per_tick: usize) -> Self {
        Self {
            max_events_per_tick: max_events_per_tick.max(1),
            callback_errors: 0,
            events_forwarded: 0,
        }
    }

    /// Forwards a single [`GameplayEvent`] to `scripting` with full error isolation.
    pub fn forward_event(
        &mut self,
        scripting: &mut ScriptingEngine,
        event: &GameplayEvent,
    ) -> ScriptDispatchSummary {
        let script_ev = match event {
            GameplayEvent::Tick { tick } => ScriptEvent::Tick { tick: *tick },
            other => {
                let payload = serde_json::to_string(other).unwrap_or_else(|_| "{}".to_owned());
                ScriptEvent::Custom {
                    topic: other.topic().to_owned(),
                    payload,
                }
            }
        };
        match scripting.dispatch_event(&script_ev) {
            Ok(rep) => {
                self.events_forwarded = self.events_forwarded.saturating_add(1);
                let err_count = rep.errors.len();
                self.callback_errors = self.callback_errors.saturating_add(err_count as u64);
                ScriptDispatchSummary {
                    delivered: rep.delivered,
                    errors: err_count,
                    cancelled: rep.cancelled,
                }
            }
            Err(_) => {
                self.callback_errors = self.callback_errors.saturating_add(1);
                ScriptDispatchSummary {
                    delivered: 0,
                    errors: 1,
                    cancelled: false,
                }
            }
        }
    }

    /// Forwards a bounded slice of events (capped at `max_events_per_tick`).
    pub fn forward_batch(
        &mut self,
        scripting: &mut ScriptingEngine,
        events: &[GameplayEvent],
    ) -> Vec<ScriptDispatchSummary> {
        let limit = events.len().min(self.max_events_per_tick);
        events[..limit]
            .iter()
            .map(|ev| self.forward_event(scripting, ev))
            .collect()
    }

    /// Total script callback errors observed.
    pub const fn callback_errors(&self) -> u64 {
        self.callback_errors
    }

    /// Total gameplay events forwarded to scripting.
    pub const fn events_forwarded(&self) -> u64 {
        self.events_forwarded
    }
}
