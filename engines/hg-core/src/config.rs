//! Engine configuration and validation.

use serde::{Deserialize, Serialize};

use crate::error::ConfigError;

/// Default human-readable engine instance name.
pub const DEFAULT_ENGINE_NAME: &str = "hg-core";

/// Maximum allowed UTF-8 byte length for [`EngineConfig::name`].
pub const MAX_ENGINE_NAME_LEN: usize = 64;

/// Default capacity of the bounded lifecycle event history ring.
pub const DEFAULT_LIFECYCLE_HISTORY_CAPACITY: usize = 64;

/// Minimum allowed capacity of the bounded lifecycle event history ring.
pub const MIN_LIFECYCLE_HISTORY_CAPACITY: usize = 1;

/// Maximum allowed capacity of the bounded lifecycle event history ring.
pub const MAX_LIFECYCLE_HISTORY_CAPACITY: usize = 4096;

/// Validated core configuration for an HG Core Engine instance.
///
/// Later Phase 2 milestones extend configuration incrementally (for example,
/// fixed-timestep loop, worker pool, and memory budget settings).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineConfig {
    /// Human-readable engine instance identifier (1..=64 UTF-8 bytes, not whitespace-only).
    pub name: String,
    /// Maximum number of [`LifecycleEvent`](crate::LifecycleEvent) entries retained in memory
    /// (valid range: `1..=4096`).
    pub lifecycle_history_capacity: usize,
    /// Whether cleanup errors during shutdown are propagated as
    /// [`EngineError::ShutdownFailed`](crate::EngineError::ShutdownFailed) after reaching
    /// [`EngineState::Stopped`](crate::EngineState::Stopped).
    ///
    /// When `false`, cleanup failures are still recorded in
    /// [`EngineLifecycle::last_error`](crate::EngineLifecycle::last_error) and logged via
    /// `tracing::warn!`, while `shutdown_with` returns `Ok(true)`.
    pub strict_shutdown: bool,
    /// Whether lifecycle state transitions emit structured `tracing` events.
    pub enable_lifecycle_tracing: bool,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            name: DEFAULT_ENGINE_NAME.to_owned(),
            lifecycle_history_capacity: DEFAULT_LIFECYCLE_HISTORY_CAPACITY,
            strict_shutdown: true,
            enable_lifecycle_tracing: true,
        }
    }
}

impl EngineConfig {
    /// Validates all configuration invariants.
    ///
    /// Returns a typed [`ConfigError`] describing the first violated constraint.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.name.trim().is_empty() {
            return Err(ConfigError::EmptyEngineName);
        }
        if self.name.len() > MAX_ENGINE_NAME_LEN {
            return Err(ConfigError::EngineNameTooLong {
                len: self.name.len(),
                max: MAX_ENGINE_NAME_LEN,
            });
        }
        if !(MIN_LIFECYCLE_HISTORY_CAPACITY..=MAX_LIFECYCLE_HISTORY_CAPACITY)
            .contains(&self.lifecycle_history_capacity)
        {
            return Err(ConfigError::InvalidHistoryCapacity {
                value: self.lifecycle_history_capacity,
                min: MIN_LIFECYCLE_HISTORY_CAPACITY,
                max: MAX_LIFECYCLE_HISTORY_CAPACITY,
            });
        }
        Ok(())
    }

    /// Consumes and validates this configuration, returning `self` on success.
    pub fn validated(self) -> Result<Self, ConfigError> {
        self.validate()?;
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_valid() {
        let cfg = EngineConfig::default();
        assert_eq!(cfg.name, DEFAULT_ENGINE_NAME);
        assert_eq!(
            cfg.lifecycle_history_capacity,
            DEFAULT_LIFECYCLE_HISTORY_CAPACITY
        );
        assert!(cfg.strict_shutdown);
        assert!(cfg.enable_lifecycle_tracing);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn rejects_empty_or_whitespace_engine_name() {
        for bad in ["", " ", "   \t\n  "] {
            let cfg = EngineConfig {
                name: bad.to_owned(),
                ..EngineConfig::default()
            };
            assert_eq!(cfg.validate(), Err(ConfigError::EmptyEngineName));
        }
    }

    #[test]
    fn engine_name_length_boundaries() {
        let at_max = EngineConfig {
            name: "a".repeat(MAX_ENGINE_NAME_LEN),
            ..EngineConfig::default()
        };
        assert!(at_max.validate().is_ok());

        let over_max = EngineConfig {
            name: "a".repeat(MAX_ENGINE_NAME_LEN + 1),
            ..EngineConfig::default()
        };
        assert_eq!(
            over_max.validate(),
            Err(ConfigError::EngineNameTooLong {
                len: MAX_ENGINE_NAME_LEN + 1,
                max: MAX_ENGINE_NAME_LEN,
            })
        );
    }

    #[test]
    fn history_capacity_boundaries() {
        for valid in [
            MIN_LIFECYCLE_HISTORY_CAPACITY,
            DEFAULT_LIFECYCLE_HISTORY_CAPACITY,
            MAX_LIFECYCLE_HISTORY_CAPACITY,
        ] {
            let cfg = EngineConfig {
                lifecycle_history_capacity: valid,
                ..EngineConfig::default()
            };
            assert!(cfg.validate().is_ok());
        }

        for invalid in [
            MIN_LIFECYCLE_HISTORY_CAPACITY - 1,
            MAX_LIFECYCLE_HISTORY_CAPACITY + 1,
        ] {
            let cfg = EngineConfig {
                lifecycle_history_capacity: invalid,
                ..EngineConfig::default()
            };
            assert_eq!(
                cfg.validate(),
                Err(ConfigError::InvalidHistoryCapacity {
                    value: invalid,
                    min: MIN_LIFECYCLE_HISTORY_CAPACITY,
                    max: MAX_LIFECYCLE_HISTORY_CAPACITY,
                })
            );
        }
    }

    #[test]
    fn validated_returns_owned_config_or_error() {
        let ok = EngineConfig::default().validated();
        assert!(ok.is_ok());

        let err = EngineConfig {
            lifecycle_history_capacity: 0,
            ..EngineConfig::default()
        }
        .validated();
        assert!(matches!(
            err,
            Err(ConfigError::InvalidHistoryCapacity { value: 0, .. })
        ));
    }

    #[test]
    fn config_roundtrips_json_camel_case() {
        let cfg = EngineConfig {
            name: "voxel-test".to_owned(),
            lifecycle_history_capacity: 128,
            strict_shutdown: false,
            enable_lifecycle_tracing: false,
        };
        let json = serde_json::to_string(&cfg).expect("serialize EngineConfig");
        assert!(json.contains("lifecycleHistoryCapacity"));
        assert!(json.contains("strictShutdown"));
        assert!(json.contains("enableLifecycleTracing"));
        let decoded: EngineConfig = serde_json::from_str(&json).expect("deserialize EngineConfig");
        assert_eq!(decoded, cfg);
    }
}
