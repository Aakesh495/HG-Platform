//! Versioned, typed, deterministic game-rule definitions and validation.
//!
//! Generic engine-level rule container — contains zero game-specific mechanics.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{GameplayError, GameplayResult};

/// Maximum length for a rule key in bytes.
pub const MAX_RULE_KEY_LEN: usize = 64;
/// Maximum number of rules registered simultaneously.
pub const MAX_GAME_RULES: usize = 256;

/// Strongly typed rule value variants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type", content = "value")]
pub enum RuleValue {
    /// Boolean flag rule.
    Bool(bool),
    /// Signed integer rule.
    Int(i64),
    /// Finite floating-point rule.
    Float(f64),
    /// Bounded UTF-8 string rule.
    Text(String),
}

impl RuleValue {
    /// Returns `true` when `other` has the exact same value variant type.
    pub const fn same_type(&self, other: &Self) -> bool {
        matches!(
            (self, other),
            (Self::Bool(_), Self::Bool(_))
                | (Self::Int(_), Self::Int(_))
                | (Self::Float(_), Self::Float(_))
                | (Self::Text(_), Self::Text(_))
        )
    }
}

/// Optional numeric bounds enforced deterministically on updates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleDefinition {
    /// Stable rule key (`[a-z0-9_.-]`, `1..=64` bytes).
    pub key: String,
    /// Default typed value.
    pub default_value: RuleValue,
    /// Human-readable description.
    pub description: String,
    /// Inclusive minimum for `Int` rules.
    #[serde(default)]
    pub min_int: Option<i64>,
    /// Inclusive maximum for `Int` rules.
    #[serde(default)]
    pub max_int: Option<i64>,
    /// Inclusive minimum for `Float` rules.
    #[serde(default)]
    pub min_float: Option<f64>,
    /// Inclusive maximum for `Float` rules.
    #[serde(default)]
    pub max_float: Option<f64>,
    /// Maximum UTF-8 byte length for `Text` rules.
    #[serde(default)]
    pub max_text_len: Option<usize>,
}

impl RuleDefinition {
    /// Validates a candidate `value` against this rule's type and bounds.
    pub fn validate_value(&self, value: &RuleValue) -> GameplayResult<()> {
        if !self.default_value.same_type(value) {
            return Err(GameplayError::InvalidRule {
                key: self.key.clone(),
                reason: "rule value type mismatch".to_owned(),
            });
        }
        match value {
            RuleValue::Bool(_) => Ok(()),
            RuleValue::Int(v) => {
                if let Some(min) = self.min_int {
                    if *v < min {
                        return Err(GameplayError::InvalidRule {
                            key: self.key.clone(),
                            reason: format!("value {v} is below minimum {min}"),
                        });
                    }
                }
                if let Some(max) = self.max_int {
                    if *v > max {
                        return Err(GameplayError::InvalidRule {
                            key: self.key.clone(),
                            reason: format!("value {v} exceeds maximum {max}"),
                        });
                    }
                }
                Ok(())
            }
            RuleValue::Float(v) => {
                if !v.is_finite() {
                    return Err(GameplayError::InvalidRule {
                        key: self.key.clone(),
                        reason: "float rule value must be finite".to_owned(),
                    });
                }
                if let Some(min) = self.min_float {
                    if *v < min {
                        return Err(GameplayError::InvalidRule {
                            key: self.key.clone(),
                            reason: format!("value {v} is below minimum {min}"),
                        });
                    }
                }
                if let Some(max) = self.max_float {
                    if *v > max {
                        return Err(GameplayError::InvalidRule {
                            key: self.key.clone(),
                            reason: format!("value {v} exceeds maximum {max}"),
                        });
                    }
                }
                Ok(())
            }
            RuleValue::Text(s) => {
                let cap = self.max_text_len.unwrap_or(128);
                if s.len() > cap || s.chars().any(char::is_control) {
                    return Err(GameplayError::InvalidRule {
                        key: self.key.clone(),
                        reason: format!(
                            "text value must be <= {cap} bytes with no control characters"
                        ),
                    });
                }
                Ok(())
            }
        }
    }
}

/// Serializable versioned configuration snapshot of active game rules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameRulesConfig {
    /// Monotonic schema version (`>= 1`).
    pub rules_version: u32,
    /// Deterministic sorted map of rule keys to current values.
    pub values: BTreeMap<String, RuleValue>,
}

/// Deterministic registry owning typed rule definitions and validated runtime values.
#[derive(Debug, Clone)]
pub struct GameRulesRegistry {
    rules_version: u32,
    definitions: BTreeMap<String, RuleDefinition>,
    values: BTreeMap<String, RuleValue>,
}

impl GameRulesRegistry {
    /// Creates a new registry at `rules_version` (`>= 1`).
    pub fn new(rules_version: u32) -> Self {
        Self {
            rules_version: rules_version.max(1),
            definitions: BTreeMap::new(),
            values: BTreeMap::new(),
        }
    }

    /// Returns the active rules schema version.
    pub const fn rules_version(&self) -> u32 {
        self.rules_version
    }

    /// Registers a validated [`RuleDefinition`] and initializes its value to `default_value`.
    pub fn register_rule(&mut self, def: RuleDefinition) -> GameplayResult<()> {
        validate_rule_key(&def.key)?;
        if self.definitions.len() >= MAX_GAME_RULES {
            return Err(GameplayError::CapacityExceeded_internal(&def.key));
        }
        if self.definitions.contains_key(&def.key) {
            return Err(GameplayError::InvalidRule {
                key: def.key,
                reason: "rule already registered".to_owned(),
            });
        }
        def.validate_value(&def.default_value)?;
        let key = def.key.clone();
        let val = def.default_value.clone();
        self.definitions.insert(key.clone(), def);
        self.values.insert(key, val);
        Ok(())
    }

    /// Updates a registered rule safely after type and bounds checks.
    pub fn set_rule(&mut self, key: &str, value: RuleValue) -> GameplayResult<()> {
        let def = self
            .definitions
            .get(key)
            .ok_or_else(|| GameplayError::InvalidRule {
                key: key.to_owned(),
                reason: "unknown rule key".to_owned(),
            })?;
        def.validate_value(&value)?;
        self.values.insert(key.to_owned(), value);
        Ok(())
    }

    /// Reads the current typed value of `key`.
    pub fn get(&self, key: &str) -> Option<&RuleValue> {
        self.values.get(key)
    }

    /// Convenience boolean rule lookup.
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        match self.values.get(key) {
            Some(RuleValue::Bool(v)) => Some(*v),
            _ => None,
        }
    }

    /// Convenience integer rule lookup.
    pub fn get_int(&self, key: &str) -> Option<i64> {
        match self.values.get(key) {
            Some(RuleValue::Int(v)) => Some(*v),
            _ => None,
        }
    }

    /// Convenience float rule lookup.
    pub fn get_float(&self, key: &str) -> Option<f64> {
        match self.values.get(key) {
            Some(RuleValue::Float(v)) => Some(*v),
            _ => None,
        }
    }

    /// Exports a versioned snapshot for saves or networking inspection.
    pub fn snapshot(&self) -> GameRulesConfig {
        GameRulesConfig {
            rules_version: self.rules_version,
            values: self.values.clone(),
        }
    }

    /// Atomically applies all updates from `config` (all-or-nothing validation).
    pub fn apply_snapshot(&mut self, config: &GameRulesConfig) -> GameplayResult<()> {
        if config.rules_version != self.rules_version {
            return Err(GameplayError::InvalidRule {
                key: "*".to_owned(),
                reason: format!(
                    "rules version mismatch (got {}, expected {})",
                    config.rules_version, self.rules_version
                ),
            });
        }
        // Pre-validate every entry before mutating live state.
        for (k, v) in &config.values {
            let def = self
                .definitions
                .get(k)
                .ok_or_else(|| GameplayError::InvalidRule {
                    key: k.clone(),
                    reason: "unknown rule key in snapshot".to_owned(),
                })?;
            def.validate_value(v)?;
        }
        for (k, v) in &config.values {
            self.values.insert(k.clone(), v.clone());
        }
        Ok(())
    }

    /// Total registered rule count.
    pub fn len(&self) -> usize {
        self.definitions.len()
    }

    /// Returns `true` if no rules are registered.
    pub fn is_empty(&self) -> bool {
        self.definitions.is_empty()
    }
}

fn validate_rule_key(key: &str) -> GameplayResult<()> {
    if key.is_empty() || key.len() > MAX_RULE_KEY_LEN {
        return Err(GameplayError::InvalidRule {
            key: key.to_owned(),
            reason: format!("rule key length must be 1..={MAX_RULE_KEY_LEN}"),
        });
    }
    if !key.bytes().all(|b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.' || b == b'-'
    }) {
        return Err(GameplayError::InvalidRule {
            key: key.to_owned(),
            reason: "rule key may only contain [a-z0-9_.-]".to_owned(),
        });
    }
    Ok(())
}

trait InternalErrExt {
    #[allow(non_snake_case)]
    fn CapacityExceeded_internal(key: &str) -> GameplayError;
}

impl InternalErrExt for GameplayError {
    fn CapacityExceeded_internal(key: &str) -> GameplayError {
        GameplayError::InvalidRule {
            key: key.to_owned(),
            reason: format!("maximum rule limit {MAX_GAME_RULES} reached"),
        }
    }
}
