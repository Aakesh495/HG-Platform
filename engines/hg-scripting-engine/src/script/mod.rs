//! Strongly typed script identities, ownership, priority, and lifecycle state machine.

use std::fmt;
use std::str::FromStr;

use hg_mod_engine::ModId;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{ScriptError, ScriptResult};

/// Maximum UTF-8 byte length of a [`ScriptId`].
pub const MAX_SCRIPT_ID_LEN: usize = 64;
/// Minimum UTF-8 byte length of a [`ScriptId`].
pub const MIN_SCRIPT_ID_LEN: usize = 2;

const RESERVED_EXACT: &[&str] = &["hg", "engine", "core", "system", "internal", "native"];
const RESERVED_PREFIXES: &[&str] = &["hg.", "hg_", "hg-", "engine.", "core.", "system."];

/// Strictly validated lowercase script identifier (`[a-z0-9_.-]`, 2..=64 bytes).
///
/// Rejects reserved HG Platform prefixes and path-unsafe patterns (`..`, trailing `.`).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScriptId(String);

impl ScriptId {
    /// Parses and validates a raw script identifier string.
    pub fn parse(raw: &str) -> ScriptResult<Self> {
        let len = raw.len();
        if !(MIN_SCRIPT_ID_LEN..=MAX_SCRIPT_ID_LEN).contains(&len) {
            return Err(ScriptError::InvalidScriptId {
                raw: raw.to_owned(),
                reason: format!("length must be within {MIN_SCRIPT_ID_LEN}..={MAX_SCRIPT_ID_LEN}"),
            });
        }
        let bytes = raw.as_bytes();
        if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
            return Err(ScriptError::InvalidScriptId {
                raw: raw.to_owned(),
                reason: "must start with lowercase ASCII letter or digit".to_owned(),
            });
        }
        for &b in bytes {
            let ok =
                b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-' || b == b'.';
            if !ok {
                return Err(ScriptError::InvalidScriptId {
                    raw: raw.to_owned(),
                    reason: "contains disallowed character (only [a-z0-9_.-] allowed)".to_owned(),
                });
            }
        }
        if raw.contains("..") || raw.ends_with('.') {
            return Err(ScriptError::InvalidScriptId {
                raw: raw.to_owned(),
                reason: "must not contain '..' or end with '.'".to_owned(),
            });
        }
        if RESERVED_EXACT.contains(&raw) || RESERVED_PREFIXES.iter().any(|p| raw.starts_with(p)) {
            return Err(ScriptError::InvalidScriptId {
                raw: raw.to_owned(),
                reason: "uses a reserved HG Platform identifier or prefix".to_owned(),
            });
        }
        Ok(Self(raw.to_owned()))
    }

    /// Returns the validated identifier string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ScriptId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ScriptId({})", self.0)
    }
}

impl fmt::Display for ScriptId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for ScriptId {
    type Err = ScriptError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for ScriptId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ScriptId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// Strictly parsed semantic version for a script.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScriptVersion(semver::Version);

impl ScriptVersion {
    /// Parses a strict SemVer string.
    pub fn parse(raw: &str) -> ScriptResult<Self> {
        let v = semver::Version::parse(raw).map_err(|e| ScriptError::InvalidVersion {
            raw: raw.to_owned(),
            reason: e.to_string(),
        })?;
        Ok(Self(v))
    }

    /// Returns the inner [`semver::Version`].
    pub const fn inner(&self) -> &semver::Version {
        &self.0
    }
}

impl fmt::Debug for ScriptVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ScriptVersion({})", self.0)
    }
}

impl fmt::Display for ScriptVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Serialize for ScriptVersion {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}

impl<'de> Deserialize<'de> for ScriptVersion {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// Strictly parsed SemVer requirement constraint.
#[derive(Clone, PartialEq, Eq)]
pub struct ScriptVersionReq(semver::VersionReq);

impl ScriptVersionReq {
    /// Parses a SemVer constraint string (1..=128 bytes).
    pub fn parse(raw: &str) -> ScriptResult<Self> {
        if raw.trim().is_empty() || raw.len() > 128 {
            return Err(ScriptError::InvalidVersion {
                raw: raw.to_owned(),
                reason: "version requirement must be 1..=128 bytes".to_owned(),
            });
        }
        let req = semver::VersionReq::parse(raw).map_err(|e| ScriptError::InvalidVersion {
            raw: raw.to_owned(),
            reason: e.to_string(),
        })?;
        Ok(Self(req))
    }

    /// Returns `true` if `version` satisfies this requirement.
    pub fn matches(&self, version: &ScriptVersion) -> bool {
        self.0.matches(version.inner())
    }
}

impl fmt::Debug for ScriptVersionReq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ScriptVersionReq({})", self.0)
    }
}

impl fmt::Display for ScriptVersionReq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Serialize for ScriptVersionReq {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}

impl<'de> Deserialize<'de> for ScriptVersionReq {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// Ownership association for a script instance.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum ScriptOwner {
    /// Standalone host-registered script (bounded by host policy).
    Standalone,
    /// Script owned by a registered HG Mod (permissions bounded by parent mod).
    Mod {
        /// Owning mod ID.
        mod_id: ModId,
    },
}

/// Immutable identity pairing a [`ScriptId`], exact [`ScriptVersion`], and [`ScriptOwner`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptIdentity {
    /// Unique script identifier.
    pub id: ScriptId,
    /// Semantic version.
    pub version: ScriptVersion,
    /// Ownership binding.
    pub owner: ScriptOwner,
}

impl ScriptIdentity {
    /// Constructs a new [`ScriptIdentity`].
    pub const fn new(id: ScriptId, version: ScriptVersion, owner: ScriptOwner) -> Self {
        Self { id, version, owner }
    }
}

impl fmt::Display for ScriptIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.id, self.version)
    }
}

/// Scheduling priority bucket for script tasks.
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ScriptPriority {
    /// Background/non-urgent script work.
    Low = 0,
    /// Default script priority.
    #[default]
    Normal = 1,
    /// Time-sensitive gameplay hooks.
    High = 2,
    /// Host-approved high-priority coordination hooks.
    Critical = 3,
}

/// Explicit lifecycle state machine for managed scripts.
///
/// Primary flow:
/// `Discovered → Validated → Prepared → Loaded → Active ⇄ Suspended → Unloading → Unloaded`
///
/// Any failure moves explicitly to [`ScriptLifecycleState::Failed`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptLifecycleState {
    /// Manifest discovered but not yet validated.
    #[default]
    Discovered,
    /// Manifest, compatibility, and capabilities validated.
    Validated,
    /// Module compiled, imports verified, and storage/config prepared.
    Prepared,
    /// Isolated runtime store instantiated (callbacks not active yet).
    Loaded,
    /// Script initialized and eligible for ticks, events, and scheduled tasks.
    Active,
    /// Execution paused (e.g., cooldown or budget exhaustion policy); state retained.
    Suspended,
    /// Orderly cleanup of tasks, subscriptions, storage flush, and runtime drop.
    Unloading,
    /// Completely unloaded with zero active handles or subscriptions.
    Unloaded,
    /// Error state isolating a failed script from siblings.
    Failed,
}

impl ScriptLifecycleState {
    /// Returns `true` if transitioning from `self` to `next` is permitted.
    pub const fn can_transition_to(self, next: Self) -> bool {
        use ScriptLifecycleState::*;
        matches!(
            (self, next),
            (Discovered, Validated | Failed | Unloaded)
                | (Validated, Prepared | Failed | Unloading | Unloaded)
                | (Prepared, Loaded | Failed | Unloading | Unloaded)
                | (Loaded, Active | Suspended | Unloading | Failed)
                | (Active, Suspended | Unloading | Failed)
                | (Suspended, Active | Unloading | Failed)
                | (Unloading, Unloaded | Failed)
                | (Unloaded, Validated | Prepared)
                | (Failed, Unloading | Unloaded | Validated)
        )
    }

    /// Validates and returns `next`, or [`ScriptError::InvalidTransition`].
    pub fn transition(self, script_id: &ScriptId, next: Self) -> ScriptResult<Self> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(ScriptError::InvalidTransition {
                script_id: script_id.clone(),
                from: self,
                to: next,
            })
        }
    }
}

/// Immutable diagnostic record for one lifecycle state transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptLifecycleEvent {
    /// Affected script ID.
    pub script_id: ScriptId,
    /// Previous state.
    pub from: ScriptLifecycleState,
    /// New state.
    pub to: ScriptLifecycleState,
    /// Optional redacted detail.
    pub reason: Option<String>,
}
