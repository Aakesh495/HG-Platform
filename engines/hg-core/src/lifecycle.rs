//! Deterministic engine lifecycle state machine.
//!
//! Follows the approved transition matrix in
//! `docs/architecture/phase-2/ENGINE_LIFECYCLE.md`.
//!
//! - Low-level [`EngineLifecycle::transition_to`] strictly enforces the transition
//!   table and rejects self-transitions and invalid transitions without mutating state.
//! - High-level operations ([`EngineLifecycle::pause`], [`EngineLifecycle::resume`],
//!   [`EngineLifecycle::fail`], [`EngineLifecycle::shutdown`], and
//!   [`EngineLifecycle::shutdown_with`]) provide documented idempotent semantics.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::EngineConfig;
use crate::error::{EngineError, EngineResult};

/// Explicit operational state of an HG Core Engine instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EngineState {
    /// Constructed, not yet initialized.
    Created,
    /// Currently initializing subsystems or resources.
    Initializing,
    /// Successfully initialized and ready to start.
    Initialized,
    /// Currently starting runtime execution.
    Starting,
    /// Actively running.
    Running,
    /// Temporarily paused.
    Paused,
    /// Performing orderly teardown.
    ShuttingDown,
    /// Terminal stopped state. Create a fresh instance to run again.
    Stopped,
    /// Encountered a fatal error and must shut down cleanly.
    Failed,
}

impl EngineState {
    /// Returns `true` if transitioning directly from `self` to `next` is legal.
    ///
    /// Self-transitions are explicitly disallowed at the transition-table level;
    /// idempotent repeated calls are handled by the high-level methods on
    /// [`EngineLifecycle`].
    pub fn can_transition_to(self, next: Self) -> bool {
        use EngineState::*;
        matches!(
            (self, next),
            (Created, Initializing | ShuttingDown | Failed)
                | (Initializing, Initialized | Failed)
                | (Initialized, Starting | ShuttingDown | Failed)
                | (Starting, Running | Failed)
                | (Running, Paused | ShuttingDown | Failed)
                | (Paused, Running | ShuttingDown | Failed)
                | (Failed, ShuttingDown)
                | (ShuttingDown, Stopped)
        )
    }

    /// Returns `true` when the engine is in `Running` or `Paused`.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Paused)
    }

    /// Returns `true` when the engine has reached the terminal `Stopped` state.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Stopped)
    }

    /// Returns a human-readable state label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Created => "Created",
            Self::Initializing => "Initializing",
            Self::Initialized => "Initialized",
            Self::Starting => "Starting",
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::ShuttingDown => "ShuttingDown",
            Self::Stopped => "Stopped",
            Self::Failed => "Failed",
        }
    }
}

/// Immutable record of a single completed lifecycle transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LifecycleEvent {
    /// Previous engine state.
    pub from: EngineState,
    /// New engine state.
    pub to: EngineState,
    /// Monotonic nanoseconds elapsed since the [`EngineLifecycle`] was created.
    pub timestamp_ns: u64,
    /// Optional reason associated with the transition (for example, an error summary).
    pub reason: Option<String>,
}

/// Tracks engine state, enforces legal transitions, records bounded history,
/// and provides safe, idempotent shutdown cleanup.
pub struct EngineLifecycle {
    name: String,
    state: EngineState,
    created_at: Instant,
    last_error: Option<String>,
    history: VecDeque<LifecycleEvent>,
    history_capacity: usize,
    strict_shutdown: bool,
    enable_tracing: bool,
}

impl EngineLifecycle {
    /// Creates a new lifecycle controller starting in [`EngineState::Created`].
    ///
    /// Validates `config` before constructing the instance.
    pub fn new(config: &EngineConfig) -> EngineResult<Self> {
        config.validate()?;
        Ok(Self {
            name: config.name.clone(),
            state: EngineState::Created,
            created_at: Instant::now(),
            last_error: None,
            history: VecDeque::with_capacity(config.lifecycle_history_capacity.min(64)),
            history_capacity: config.lifecycle_history_capacity,
            strict_shutdown: config.strict_shutdown,
            enable_tracing: config.enable_lifecycle_tracing,
        })
    }

    /// Creates a new lifecycle controller using [`EngineConfig::default`].
    pub fn with_defaults() -> Self {
        let cfg = EngineConfig::default();
        Self {
            name: cfg.name,
            state: EngineState::Created,
            created_at: Instant::now(),
            last_error: None,
            history: VecDeque::with_capacity(cfg.lifecycle_history_capacity),
            history_capacity: cfg.lifecycle_history_capacity,
            strict_shutdown: cfg.strict_shutdown,
            enable_tracing: cfg.enable_lifecycle_tracing,
        }
    }

    /// Returns the configured engine name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the current [`EngineState`].
    pub fn state(&self) -> EngineState {
        self.state
    }

    /// Returns the most recent recorded error message, if any.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Returns the bounded ring of completed [`LifecycleEvent`] records (oldest first).
    pub fn history(&self) -> &VecDeque<LifecycleEvent> {
        &self.history
    }

    /// Returns the configured maximum history ring capacity.
    pub fn history_capacity(&self) -> usize {
        self.history_capacity
    }

    /// Returns monotonic elapsed time since this lifecycle was created.
    pub fn uptime(&self) -> Duration {
        self.created_at.elapsed()
    }

    /// Strictly transitions to `next` according to [`EngineState::can_transition_to`].
    ///
    /// On violation, returns [`EngineError::InvalidTransition`] without mutating state
    /// or appending to history.
    pub fn transition_to(&mut self, next: EngineState) -> EngineResult<LifecycleEvent> {
        self.transition_to_with_reason(next, None)
    }

    /// Strictly transitions to `next` with an optional diagnostic reason.
    ///
    /// On violation, returns [`EngineError::InvalidTransition`] without mutating state
    /// or appending to history.
    pub fn transition_to_with_reason(
        &mut self,
        next: EngineState,
        reason: Option<String>,
    ) -> EngineResult<LifecycleEvent> {
        let from = self.state;
        if !from.can_transition_to(next) {
            return Err(EngineError::InvalidTransition { from, to: next });
        }

        let elapsed = self.created_at.elapsed();
        let timestamp_ns = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
        let event = LifecycleEvent {
            from,
            to: next,
            timestamp_ns,
            reason,
        };

        self.state = next;
        if self.history.len() == self.history_capacity {
            self.history.pop_front();
        }
        self.history.push_back(event.clone());

        if self.enable_tracing {
            tracing::debug!(
                engine = %self.name,
                from = from.label(),
                to = next.label(),
                reason = event.reason.as_deref().unwrap_or(""),
                "engine lifecycle transition"
            );
        }

        Ok(event)
    }

    /// Transitions `Created -> Initializing`.
    pub fn begin_initialize(&mut self) -> EngineResult<()> {
        self.transition_to(EngineState::Initializing)?;
        Ok(())
    }

    /// Transitions `Initializing -> Initialized`.
    pub fn finish_initialize(&mut self) -> EngineResult<()> {
        self.transition_to(EngineState::Initialized)?;
        Ok(())
    }

    /// Transitions `Initialized -> Starting`.
    pub fn begin_start(&mut self) -> EngineResult<()> {
        self.transition_to(EngineState::Starting)?;
        Ok(())
    }

    /// Transitions `Starting -> Running`.
    pub fn finish_start(&mut self) -> EngineResult<()> {
        self.transition_to(EngineState::Running)?;
        Ok(())
    }

    /// Pauses a running engine (`Running -> Paused`).
    ///
    /// Returns `Ok(true)` when a transition occurred and `Ok(false)` when the engine
    /// was already [`EngineState::Paused`] (idempotent no-op). All other states return
    /// [`EngineError::InvalidTransition`].
    pub fn pause(&mut self) -> EngineResult<bool> {
        match self.state {
            EngineState::Paused => Ok(false),
            EngineState::Running => {
                self.transition_to(EngineState::Paused)?;
                Ok(true)
            }
            from => Err(EngineError::InvalidTransition {
                from,
                to: EngineState::Paused,
            }),
        }
    }

    /// Resumes a paused engine (`Paused -> Running`).
    ///
    /// Returns `Ok(true)` when a transition occurred and `Ok(false)` when the engine
    /// was already [`EngineState::Running`] (idempotent no-op). All other states return
    /// [`EngineError::InvalidTransition`].
    pub fn resume(&mut self) -> EngineResult<bool> {
        match self.state {
            EngineState::Running => Ok(false),
            EngineState::Paused => {
                self.transition_to(EngineState::Running)?;
                Ok(true)
            }
            from => Err(EngineError::InvalidTransition {
                from,
                to: EngineState::Running,
            }),
        }
    }

    /// Transitions the engine to [`EngineState::Failed`] and records `reason`.
    ///
    /// Returns `Ok(true)` on transition into `Failed`. Calling `fail()` when already in
    /// [`EngineState::Failed`] is an idempotent no-op returning `Ok(false)` that preserves
    /// the original primary failure reason. Calling `fail()` after reaching terminal
    /// [`EngineState::Stopped`] returns [`EngineError::InvalidTransition`].
    pub fn fail(&mut self, reason: impl Into<String>) -> EngineResult<bool> {
        match self.state {
            EngineState::Failed => Ok(false),
            EngineState::Stopped => Err(EngineError::InvalidTransition {
                from: EngineState::Stopped,
                to: EngineState::Failed,
            }),
            _ => {
                let message = reason.into();
                self.last_error = Some(message.clone());
                self.transition_to_with_reason(EngineState::Failed, Some(message))?;
                Ok(true)
            }
        }
    }

    /// Performs an idempotent shutdown without an external cleanup hook.
    ///
    /// Returns `Ok(true)` if shutdown ran and reached [`EngineState::Stopped`], or
    /// `Ok(false)` if the engine was already shutting down or stopped.
    pub fn shutdown(&mut self) -> EngineResult<bool> {
        self.shutdown_with(|| Ok(()))
    }

    /// Performs an idempotent shutdown, invoking `cleanup` exactly once while in
    /// [`EngineState::ShuttingDown`].
    ///
    /// - From [`EngineState::ShuttingDown`] or [`EngineState::Stopped`]: returns `Ok(false)`
    ///   without invoking `cleanup`.
    /// - From [`EngineState::Initializing`] or [`EngineState::Starting`]: transitions through
    ///   [`EngineState::Failed`] first, then [`EngineState::ShuttingDown`], runs `cleanup`,
    ///   and always finishes in [`EngineState::Stopped`].
    /// - If `cleanup` returns `Err` or panics, the error is captured into `last_error`,
    ///   the engine still transitions to [`EngineState::Stopped`] (never stranded in
    ///   `ShuttingDown`), and returns [`EngineError::ShutdownFailed`] when
    ///   [`EngineConfig::strict_shutdown`] is `true` (or logs a warning and returns `Ok(true)`
    ///   when `strict_shutdown` is `false`).
    pub fn shutdown_with<F>(&mut self, cleanup: F) -> EngineResult<bool>
    where
        F: FnOnce() -> EngineResult<()>,
    {
        if matches!(self.state, EngineState::ShuttingDown | EngineState::Stopped) {
            return Ok(false);
        }

        if matches!(
            self.state,
            EngineState::Initializing | EngineState::Starting
        ) {
            let reason = "shutdown requested during startup".to_owned();
            if self.last_error.is_none() {
                self.last_error = Some(reason.clone());
            }
            self.transition_to_with_reason(EngineState::Failed, Some(reason))?;
        }

        self.transition_to(EngineState::ShuttingDown)?;

        let cleanup_error = match catch_unwind(AssertUnwindSafe(cleanup)) {
            Ok(Ok(())) => None,
            Ok(Err(err)) => Some(err.to_string()),
            Err(payload) => Some(format!(
                "cleanup panicked: {}",
                format_panic_payload(payload.as_ref())
            )),
        };

        let stop_reason = cleanup_error.clone();
        if let Some(ref msg) = cleanup_error {
            self.last_error = Some(msg.clone());
        }

        self.transition_to_with_reason(EngineState::Stopped, stop_reason)?;

        if let Some(message) = cleanup_error {
            if self.strict_shutdown {
                return Err(EngineError::ShutdownFailed { message });
            }
            if self.enable_tracing {
                tracing::warn!(
                    engine = %self.name,
                    error = %message,
                    "shutdown cleanup failed in non-strict mode; engine reached Stopped"
                );
            }
        }

        Ok(true)
    }
}

impl Drop for EngineLifecycle {
    fn drop(&mut self) {
        if !self.state.is_terminal() {
            if let Err(err) = self.shutdown() {
                if self.enable_tracing {
                    tracing::warn!(
                        engine = %self.name,
                        error = %err,
                        "best-effort EngineLifecycle shutdown failed during drop"
                    );
                }
            }
        }
    }
}

fn format_panic_payload(payload: &(dyn std::any::Any + Send)) -> &str {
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
    use std::cell::Cell;

    const ALL_STATES: [EngineState; 9] = [
        EngineState::Created,
        EngineState::Initializing,
        EngineState::Initialized,
        EngineState::Starting,
        EngineState::Running,
        EngineState::Paused,
        EngineState::ShuttingDown,
        EngineState::Stopped,
        EngineState::Failed,
    ];

    fn start_running_lifecycle() -> EngineLifecycle {
        let mut lc = EngineLifecycle::with_defaults();
        lc.begin_initialize().unwrap();
        lc.finish_initialize().unwrap();
        lc.begin_start().unwrap();
        lc.finish_start().unwrap();
        lc
    }

    #[test]
    fn initial_state_is_created_with_empty_history() {
        let lc = EngineLifecycle::with_defaults();
        assert_eq!(lc.state(), EngineState::Created);
        assert_eq!(lc.name(), crate::config::DEFAULT_ENGINE_NAME);
        assert!(lc.last_error().is_none());
        assert!(lc.history().is_empty());
        assert!(!lc.state().is_active());
        assert!(!lc.state().is_terminal());
    }

    #[test]
    fn new_rejects_invalid_config() {
        let bad = EngineConfig {
            name: "   ".to_owned(),
            ..EngineConfig::default()
        };
        let err = match EngineLifecycle::new(&bad) {
            Ok(_) => panic!("expected invalid config error"),
            Err(e) => e,
        };
        assert!(matches!(err, EngineError::Config(_)));
    }

    #[test]
    fn exhaustive_state_transition_matrix() {
        use EngineState::*;
        let expected_legal = |from: EngineState, to: EngineState| -> bool {
            matches!(
                (from, to),
                (Created, Initializing | ShuttingDown | Failed)
                    | (Initializing, Initialized | Failed)
                    | (Initialized, Starting | ShuttingDown | Failed)
                    | (Starting, Running | Failed)
                    | (Running, Paused | ShuttingDown | Failed)
                    | (Paused, Running | ShuttingDown | Failed)
                    | (Failed, ShuttingDown)
                    | (ShuttingDown, Stopped)
            )
        };

        for from in ALL_STATES {
            for to in ALL_STATES {
                assert_eq!(
                    from.can_transition_to(to),
                    expected_legal(from, to),
                    "mismatch for {from:?} -> {to:?}"
                );
            }
        }
    }

    #[test]
    fn valid_full_lifecycle_transitions_and_monotonic_history() {
        let mut lc = start_running_lifecycle();
        assert_eq!(lc.state(), EngineState::Running);
        assert!(lc.state().is_active());

        assert_eq!(lc.pause(), Ok(true));
        assert_eq!(lc.state(), EngineState::Paused);
        assert!(lc.state().is_active());

        assert_eq!(lc.resume(), Ok(true));
        assert_eq!(lc.state(), EngineState::Running);

        assert_eq!(lc.shutdown(), Ok(true));
        assert_eq!(lc.state(), EngineState::Stopped);
        assert!(lc.state().is_terminal());
        assert!(!lc.state().is_active());

        let states: Vec<(EngineState, EngineState)> =
            lc.history().iter().map(|e| (e.from, e.to)).collect();
        assert_eq!(
            states,
            vec![
                (EngineState::Created, EngineState::Initializing),
                (EngineState::Initializing, EngineState::Initialized),
                (EngineState::Initialized, EngineState::Starting),
                (EngineState::Starting, EngineState::Running),
                (EngineState::Running, EngineState::Paused),
                (EngineState::Paused, EngineState::Running),
                (EngineState::Running, EngineState::ShuttingDown),
                (EngineState::ShuttingDown, EngineState::Stopped),
            ]
        );

        let timestamps: Vec<u64> = lc.history().iter().map(|e| e.timestamp_ns).collect();
        for pair in timestamps.windows(2) {
            assert!(pair[0] <= pair[1]);
        }
    }

    #[test]
    fn invalid_transitions_do_not_mutate_state_or_history() {
        let mut lc = EngineLifecycle::with_defaults();

        let err = lc.transition_to(EngineState::Running).unwrap_err();
        assert_eq!(
            err,
            EngineError::InvalidTransition {
                from: EngineState::Created,
                to: EngineState::Running,
            }
        );
        assert_eq!(lc.state(), EngineState::Created);
        assert!(lc.history().is_empty());

        // Strict transition_to rejects self-transition.
        let self_err = lc.transition_to(EngineState::Created).unwrap_err();
        assert_eq!(
            self_err,
            EngineError::InvalidTransition {
                from: EngineState::Created,
                to: EngineState::Created,
            }
        );

        // Cannot pause or resume before running.
        assert!(matches!(
            lc.pause(),
            Err(EngineError::InvalidTransition {
                from: EngineState::Created,
                to: EngineState::Paused,
            })
        ));
        assert!(matches!(
            lc.resume(),
            Err(EngineError::InvalidTransition {
                from: EngineState::Created,
                to: EngineState::Running,
            })
        ));

        // Terminal Stopped rejects every direct transition.
        assert_eq!(lc.shutdown(), Ok(true));
        let history_len = lc.history().len();
        for next in ALL_STATES {
            assert_eq!(
                lc.transition_to(next),
                Err(EngineError::InvalidTransition {
                    from: EngineState::Stopped,
                    to: next,
                })
            );
        }
        assert_eq!(lc.history().len(), history_len);
    }

    #[test]
    fn repeated_pause_and_resume_are_idempotent() {
        let mut lc = start_running_lifecycle();
        let before = lc.history().len();

        // Resume while already Running is a no-op.
        assert_eq!(lc.resume(), Ok(false));
        assert_eq!(lc.state(), EngineState::Running);
        assert_eq!(lc.history().len(), before);

        // Pause once transitions; pausing again is a no-op.
        assert_eq!(lc.pause(), Ok(true));
        assert_eq!(lc.pause(), Ok(false));
        assert_eq!(lc.pause(), Ok(false));
        assert_eq!(lc.state(), EngineState::Paused);
        assert_eq!(lc.history().len(), before + 1);

        // Resume once transitions; resuming again is a no-op.
        assert_eq!(lc.resume(), Ok(true));
        assert_eq!(lc.resume(), Ok(false));
        assert_eq!(lc.state(), EngineState::Running);
        assert_eq!(lc.history().len(), before + 2);
    }

    #[test]
    fn repeated_shutdown_runs_cleanup_at_most_once() {
        let mut lc = start_running_lifecycle();
        let calls = Cell::new(0usize);

        let first = lc.shutdown_with(|| {
            calls.set(calls.get() + 1);
            Ok(())
        });
        assert_eq!(first, Ok(true));
        assert_eq!(lc.state(), EngineState::Stopped);
        assert_eq!(calls.get(), 1);

        let history_len = lc.history().len();
        for _ in 0..3 {
            let again = lc.shutdown_with(|| {
                calls.set(calls.get() + 1);
                Ok(())
            });
            assert_eq!(again, Ok(false));
        }
        assert_eq!(calls.get(), 1);
        assert_eq!(lc.history().len(), history_len);
    }

    #[test]
    fn shutdown_during_startup_transitions_through_failed_and_cleans_up() {
        let mut lc = EngineLifecycle::with_defaults();
        lc.begin_initialize().unwrap();
        let cleaned = Cell::new(false);

        let res = lc.shutdown_with(|| {
            cleaned.set(true);
            Ok(())
        });
        assert_eq!(res, Ok(true));
        assert!(cleaned.get());
        assert_eq!(lc.state(), EngineState::Stopped);

        let pairs: Vec<(EngineState, EngineState)> =
            lc.history().iter().map(|e| (e.from, e.to)).collect();
        assert_eq!(
            pairs,
            vec![
                (EngineState::Created, EngineState::Initializing),
                (EngineState::Initializing, EngineState::Failed),
                (EngineState::Failed, EngineState::ShuttingDown),
                (EngineState::ShuttingDown, EngineState::Stopped),
            ]
        );
    }

    #[test]
    fn failure_preserves_primary_error_and_allows_safe_shutdown() {
        let mut lc = EngineLifecycle::with_defaults();
        lc.begin_initialize().unwrap();

        assert_eq!(lc.fail("primary init failure"), Ok(true));
        assert_eq!(lc.state(), EngineState::Failed);
        assert_eq!(lc.last_error(), Some("primary init failure"));

        // Second fail() is idempotent and preserves the primary reason.
        assert_eq!(lc.fail("secondary failure"), Ok(false));
        assert_eq!(lc.last_error(), Some("primary init failure"));

        // Cannot resume/start from Failed.
        assert!(lc.transition_to(EngineState::Running).is_err());

        // Safe cleanup from Failed succeeds.
        assert_eq!(lc.shutdown(), Ok(true));
        assert_eq!(lc.state(), EngineState::Stopped);

        // Cannot fail after Stopped.
        assert_eq!(
            lc.fail("too late"),
            Err(EngineError::InvalidTransition {
                from: EngineState::Stopped,
                to: EngineState::Failed,
            })
        );
    }

    #[test]
    fn cleanup_error_still_reaches_stopped_in_strict_and_non_strict_modes() {
        let mut strict = EngineLifecycle::with_defaults();
        let res = strict.shutdown_with(|| {
            Err(EngineError::Failed {
                message: "disk full".to_owned(),
            })
        });
        assert!(matches!(res, Err(EngineError::ShutdownFailed { .. })));
        assert_eq!(strict.state(), EngineState::Stopped);
        assert!(strict.last_error().unwrap().contains("disk full"));
        // Subsequent shutdown is still an idempotent no-op.
        assert_eq!(strict.shutdown(), Ok(false));

        let non_strict_cfg = EngineConfig {
            strict_shutdown: false,
            ..EngineConfig::default()
        };
        let mut non_strict = EngineLifecycle::new(&non_strict_cfg).unwrap();
        let res = non_strict.shutdown_with(|| {
            Err(EngineError::Failed {
                message: "transient flush error".to_owned(),
            })
        });
        assert_eq!(res, Ok(true));
        assert_eq!(non_strict.state(), EngineState::Stopped);
        assert!(non_strict
            .last_error()
            .unwrap()
            .contains("transient flush error"));
    }

    #[test]
    fn cleanup_panic_is_caught_and_transitions_to_stopped() {
        let mut lc = EngineLifecycle::with_defaults();
        let res = lc.shutdown_with(|| panic!("boom during teardown"));
        match res {
            Err(EngineError::ShutdownFailed { message }) => {
                assert!(message.contains("boom during teardown"));
            }
            other => panic!("expected ShutdownFailed, got {other:?}"),
        }
        assert_eq!(lc.state(), EngineState::Stopped);
        assert_eq!(lc.shutdown(), Ok(false));
    }

    #[test]
    fn history_ring_is_bounded() {
        let cfg = EngineConfig {
            lifecycle_history_capacity: 3,
            ..EngineConfig::default()
        };
        let mut lc = EngineLifecycle::new(&cfg).unwrap();
        assert_eq!(lc.history_capacity(), 3);

        lc.begin_initialize().unwrap();
        lc.finish_initialize().unwrap();
        lc.begin_start().unwrap();
        lc.finish_start().unwrap();
        assert_eq!(lc.pause(), Ok(true));

        assert_eq!(lc.history().len(), 3);
        let pairs: Vec<(EngineState, EngineState)> =
            lc.history().iter().map(|e| (e.from, e.to)).collect();
        assert_eq!(
            pairs,
            vec![
                (EngineState::Initialized, EngineState::Starting),
                (EngineState::Starting, EngineState::Running),
                (EngineState::Running, EngineState::Paused),
            ]
        );
    }

    #[test]
    fn lifecycle_event_and_state_roundtrip_json() {
        let mut lc = EngineLifecycle::with_defaults();
        let ev = lc
            .transition_to_with_reason(EngineState::Failed, Some("simulated".to_owned()))
            .unwrap();
        let json = serde_json::to_string(&ev).expect("serialize LifecycleEvent");
        assert!(json.contains("timestampNs"));
        let decoded: LifecycleEvent =
            serde_json::from_str(&json).expect("deserialize LifecycleEvent");
        assert_eq!(decoded, ev);
    }
}
