//! Crash classification and bounded exponential-backoff restart policy for managed runtimes.
//!
//! Ensures runtimes:
//! - Never restart after an explicit user shutdown or clean zero exit.
//! - Never enter infinite crash-restart loops (`max_attempts` hard cap).
//! - Space out restart attempts using saturating, capped exponential backoff.
//! - Reset failure counts only after running healthily for `stability_reset_window`.

use std::time::{Duration, Instant};

/// Classification of how a managed runtime process terminated or became unavailable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitClassification {
    /// Operator or launcher explicitly requested stop/shutdown. Never restartable.
    CleanUserShutdown,
    /// Process exited cleanly with status 0 without user stop. Not automatically restarted.
    CleanZeroExit,
    /// Process exited abnormally with a non-zero exit code.
    CrashNonZero(i32),
    /// Process was terminated externally or by a signal without exit code.
    TerminatedBySignal,
    /// Runtime failed to respond to IPC health checks within the timeout window.
    IpcTimeout,
    /// Runtime failed during startup/handshake before reaching steady state.
    StartupFailure,
    /// Unclassified unexpected exit.
    Unknown,
}

impl ExitClassification {
    /// Maps an optional OS exit code plus whether shutdown was user-initiated.
    pub fn from_exit_status(code: Option<i32>, user_shutdown: bool) -> Self {
        if user_shutdown {
            return Self::CleanUserShutdown;
        }
        match code {
            Some(0) => Self::CleanZeroExit,
            Some(c) => Self::CrashNonZero(c),
            None => Self::TerminatedBySignal,
        }
    }

    /// Returns `true` if this exit reason is eligible for supervised restart.
    pub fn is_restartable(self) -> bool {
        matches!(
            self,
            Self::CrashNonZero(_) | Self::TerminatedBySignal | Self::IpcTimeout | Self::Unknown
        )
    }
}

/// Bounded exponential-backoff configuration controlling supervised restarts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestartPolicy {
    /// Maximum consecutive restart attempts allowed before giving up.
    pub max_attempts: u32,
    /// Delay before the first restart attempt.
    pub initial_backoff: Duration,
    /// Upper cap on any single backoff delay.
    pub max_backoff: Duration,
    /// Multiplier applied after each failed attempt (clamped to `>= 1`).
    pub backoff_multiplier: u32,
    /// Minimum healthy runtime uptime before consecutive failure count resets.
    pub stability_reset_window: Duration,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            initial_backoff: Duration::from_secs(1),
            max_backoff: Duration::from_secs(30),
            backoff_multiplier: 2,
            stability_reset_window: Duration::from_secs(60),
        }
    }
}

/// Outcome returned by [`RestartTracker::on_exit`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestartDecision {
    /// Restart is permitted after waiting `delay`.
    RestartAfter {
        /// 1-based attempt number.
        attempt: u32,
        /// Saturating capped backoff delay before relaunching.
        delay: Duration,
    },
    /// Runtime must remain stopped.
    DoNotRestart {
        /// Human-readable reason explaining why restart was suppressed.
        reason: &'static str,
    },
}

/// Stateful per-runtime tracker enforcing bounded restart attempts and explicit-stop suppression.
#[derive(Debug, Clone)]
pub struct RestartTracker {
    policy: RestartPolicy,
    attempts: u32,
    user_shutdown_requested: bool,
    last_started_at: Option<Instant>,
}

impl RestartTracker {
    /// Creates a new tracker governed by `policy`.
    pub fn new(policy: RestartPolicy) -> Self {
        Self {
            policy,
            attempts: 0,
            user_shutdown_requested: false,
            last_started_at: None,
        }
    }

    /// Returns the number of consecutive restart attempts recorded since the last reset.
    pub fn attempts(&self) -> u32 {
        self.attempts
    }

    /// Marks that a runtime launch succeeded at `now` and clears any prior user-shutdown flag.
    pub fn mark_started(&mut self, now: Instant) {
        self.user_shutdown_requested = false;
        self.last_started_at = Some(now);
    }

    /// Records an explicit user stop request so subsequent exits never trigger auto-restart.
    pub fn mark_user_shutdown(&mut self) {
        self.user_shutdown_requested = true;
    }

    /// Resets the attempt counter and user-shutdown flag manually.
    pub fn reset(&mut self) {
        self.attempts = 0;
        self.user_shutdown_requested = false;
        self.last_started_at = None;
    }

    /// Evaluates whether a runtime that exited at `now` should be restarted.
    pub fn on_exit(&mut self, classification: ExitClassification, now: Instant) -> RestartDecision {
        // Explicit user shutdown always wins — never auto-restart or loop.
        if self.user_shutdown_requested || classification == ExitClassification::CleanUserShutdown {
            self.attempts = 0;
            self.last_started_at = None;
            return RestartDecision::DoNotRestart {
                reason: "explicit user shutdown",
            };
        }

        // If the process ran healthily past the stability window, clear old failure streak.
        if let Some(started) = self.last_started_at.take() {
            if now.saturating_duration_since(started) >= self.policy.stability_reset_window {
                self.attempts = 0;
            }
        }

        if classification == ExitClassification::CleanZeroExit {
            self.attempts = 0;
            return RestartDecision::DoNotRestart {
                reason: "clean zero exit",
            };
        }

        if classification == ExitClassification::StartupFailure {
            return RestartDecision::DoNotRestart {
                reason: "startup failure requires operator intervention",
            };
        }

        if !classification.is_restartable() {
            return RestartDecision::DoNotRestart {
                reason: "non-restartable exit classification",
            };
        }

        if self.attempts >= self.policy.max_attempts {
            return RestartDecision::DoNotRestart {
                reason: "restart attempt budget exhausted",
            };
        }

        let delay = self.compute_backoff(self.attempts);
        self.attempts = self.attempts.saturating_add(1);
        RestartDecision::RestartAfter {
            attempt: self.attempts,
            delay,
        }
    }

    fn compute_backoff(&self, prior_attempts: u32) -> Duration {
        let cap = self.policy.max_backoff;
        let mult = self.policy.backoff_multiplier.max(1);
        let mut delay = self.policy.initial_backoff.min(cap);
        for _ in 0..prior_attempts {
            delay = delay.saturating_mul(mult);
            if delay >= cap {
                return cap;
            }
        }
        delay.min(cap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_restarts_after_explicit_user_shutdown() {
        let mut tracker = RestartTracker::new(RestartPolicy::default());
        let t0 = Instant::now();
        tracker.mark_started(t0);
        tracker.mark_user_shutdown();
        // Even if the process dies with a non-zero exit while stopping, user stop wins.
        assert_eq!(
            tracker.on_exit(
                ExitClassification::CrashNonZero(1),
                t0 + Duration::from_secs(2)
            ),
            RestartDecision::DoNotRestart {
                reason: "explicit user shutdown"
            }
        );
    }

    #[test]
    fn never_restarts_on_clean_zero_or_startup_failure() {
        let mut tracker = RestartTracker::new(RestartPolicy::default());
        let t0 = Instant::now();
        tracker.mark_started(t0);
        assert_eq!(
            tracker.on_exit(
                ExitClassification::CleanZeroExit,
                t0 + Duration::from_secs(1)
            ),
            RestartDecision::DoNotRestart {
                reason: "clean zero exit"
            }
        );
        assert_eq!(
            tracker.on_exit(
                ExitClassification::StartupFailure,
                t0 + Duration::from_secs(2)
            ),
            RestartDecision::DoNotRestart {
                reason: "startup failure requires operator intervention"
            }
        );
    }

    #[test]
    fn bounded_exponential_backoff_and_exhaustion() {
        let policy = RestartPolicy {
            max_attempts: 3,
            initial_backoff: Duration::from_secs(1),
            max_backoff: Duration::from_secs(5),
            backoff_multiplier: 3,
            stability_reset_window: Duration::from_secs(60),
        };
        let mut tracker = RestartTracker::new(policy);
        let t0 = Instant::now();

        assert_eq!(
            tracker.on_exit(ExitClassification::CrashNonZero(101), t0),
            RestartDecision::RestartAfter {
                attempt: 1,
                delay: Duration::from_secs(1)
            }
        );
        assert_eq!(
            tracker.on_exit(ExitClassification::TerminatedBySignal, t0),
            RestartDecision::RestartAfter {
                attempt: 2,
                delay: Duration::from_secs(3)
            }
        );
        assert_eq!(
            tracker.on_exit(ExitClassification::IpcTimeout, t0),
            RestartDecision::RestartAfter {
                attempt: 3,
                delay: Duration::from_secs(5) // capped at max_backoff
            }
        );
        assert_eq!(
            tracker.on_exit(ExitClassification::CrashNonZero(101), t0),
            RestartDecision::DoNotRestart {
                reason: "restart attempt budget exhausted"
            }
        );
        assert_eq!(tracker.attempts(), 3);
    }

    #[test]
    fn stability_window_resets_failure_counter() {
        let mut tracker = RestartTracker::new(RestartPolicy {
            max_attempts: 2,
            stability_reset_window: Duration::from_secs(30),
            ..Default::default()
        });
        let t0 = Instant::now();
        tracker.mark_started(t0);
        assert!(matches!(
            tracker.on_exit(
                ExitClassification::CrashNonZero(1),
                t0 + Duration::from_secs(5)
            ),
            RestartDecision::RestartAfter { attempt: 1, .. }
        ));

        // Now run healthily past stability window.
        let t1 = t0 + Duration::from_secs(10);
        tracker.mark_started(t1);
        assert!(matches!(
            tracker.on_exit(
                ExitClassification::CrashNonZero(2),
                t1 + Duration::from_secs(45)
            ),
            RestartDecision::RestartAfter { attempt: 1, .. }
        ));
    }

    #[test]
    fn extreme_backoff_parameters_never_overflow() {
        let policy = RestartPolicy {
            max_attempts: 10,
            initial_backoff: Duration::MAX,
            max_backoff: Duration::MAX,
            backoff_multiplier: u32::MAX,
            stability_reset_window: Duration::from_secs(60),
        };
        let mut tracker = RestartTracker::new(policy);
        let d = tracker.on_exit(ExitClassification::Unknown, Instant::now());
        assert_eq!(
            d,
            RestartDecision::RestartAfter {
                attempt: 1,
                delay: Duration::MAX
            }
        );
    }

    #[test]
    fn exit_status_classification_maps_correctly() {
        assert_eq!(
            ExitClassification::from_exit_status(Some(1), true),
            ExitClassification::CleanUserShutdown
        );
        assert_eq!(
            ExitClassification::from_exit_status(Some(0), false),
            ExitClassification::CleanZeroExit
        );
        assert_eq!(
            ExitClassification::from_exit_status(Some(42), false),
            ExitClassification::CrashNonZero(42)
        );
        assert_eq!(
            ExitClassification::from_exit_status(None, false),
            ExitClassification::TerminatedBySignal
        );
    }
}
