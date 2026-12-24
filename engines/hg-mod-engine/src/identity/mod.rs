//! Strongly typed mod identifiers, semantic versions, and compatibility constraints.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{ModError, ModResult};

/// Maximum UTF-8 byte length of a [`ModId`].
pub const MAX_MOD_ID_LEN: usize = 64;
/// Minimum UTF-8 byte length of a [`ModId`].
pub const MIN_MOD_ID_LEN: usize = 2;

/// Reserved mod IDs and prefixes owned exclusively by the HG Platform.
const RESERVED_EXACT: &[&str] = &["hg", "engine", "core", "system", "internal", "native"];
const RESERVED_PREFIXES: &[&str] = &["hg.", "hg_", "hg-", "engine.", "core.", "system."];

/// Strongly typed, validated, lowercase mod identifier.
///
/// Allowed format: `2..=64` ASCII chars starting with `[a-z0-9]`, followed by
/// `[a-z0-9_.-]`, with no consecutive dots (`..`) and no reserved HG/engine prefix.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModId(String);

impl ModId {
    /// Parses and validates a raw mod identifier string.
    pub fn parse(raw: &str) -> ModResult<Self> {
        let len = raw.len();
        if !(MIN_MOD_ID_LEN..=MAX_MOD_ID_LEN).contains(&len) {
            return Err(ModError::InvalidModId {
                raw: raw.to_owned(),
                reason: format!("length must be within {MIN_MOD_ID_LEN}..={MAX_MOD_ID_LEN}"),
            });
        }
        let bytes = raw.as_bytes();
        if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
            return Err(ModError::InvalidModId {
                raw: raw.to_owned(),
                reason: "must start with lowercase ASCII letter or digit".to_owned(),
            });
        }
        for &b in bytes {
            let ok =
                b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-' || b == b'.';
            if !ok {
                return Err(ModError::InvalidModId {
                    raw: raw.to_owned(),
                    reason: "contains disallowed character (only [a-z0-9_.-] allowed)".to_owned(),
                });
            }
        }
        if raw.contains("..") || raw.ends_with('.') {
            return Err(ModError::InvalidModId {
                raw: raw.to_owned(),
                reason: "must not contain '..' or end with '.'".to_owned(),
            });
        }
        if RESERVED_EXACT.contains(&raw) || RESERVED_PREFIXES.iter().any(|p| raw.starts_with(p)) {
            return Err(ModError::InvalidModId {
                raw: raw.to_owned(),
                reason: "uses a reserved HG Platform identifier or prefix".to_owned(),
            });
        }
        Ok(Self(raw.to_owned()))
    }

    /// Returns the validated string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ModId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ModId({})", self.0)
    }
}

impl fmt::Display for ModId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for ModId {
    type Err = ModError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for ModId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ModId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// Strictly parsed semantic version (`MAJOR.MINOR.PATCH[-pre][+build]`).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModVersion(semver::Version);

impl ModVersion {
    /// Parses a strict SemVer string.
    pub fn parse(raw: &str) -> ModResult<Self> {
        let v = semver::Version::parse(raw).map_err(|e| ModError::InvalidVersion {
            raw: raw.to_owned(),
            reason: e.to_string(),
        })?;
        Ok(Self(v))
    }

    /// Wraps an existing [`semver::Version`].
    pub const fn from_semver(v: semver::Version) -> Self {
        Self(v)
    }

    /// Accesses the inner [`semver::Version`].
    pub const fn inner(&self) -> &semver::Version {
        &self.0
    }
}

impl fmt::Debug for ModVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ModVersion({})", self.0)
    }
}

impl fmt::Display for ModVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Serialize for ModVersion {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}

impl<'de> Deserialize<'de> for ModVersion {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// Strictly parsed SemVer requirement expression (e.g., `^1.0.0`, `>=1.2, <2.0`).
#[derive(Clone, PartialEq, Eq)]
pub struct ModVersionReq(semver::VersionReq);

impl ModVersionReq {
    /// Parses a SemVer constraint string (rejects empty strings and excessive length).
    pub fn parse(raw: &str) -> ModResult<Self> {
        if raw.trim().is_empty() || raw.len() > 128 {
            return Err(ModError::InvalidVersion {
                raw: raw.to_owned(),
                reason: "version requirement must be 1..=128 bytes".to_owned(),
            });
        }
        let req = semver::VersionReq::parse(raw).map_err(|e| ModError::InvalidVersion {
            raw: raw.to_owned(),
            reason: e.to_string(),
        })?;
        Ok(Self(req))
    }

    /// Returns `true` if `version` satisfies this requirement.
    pub fn matches(&self, version: &ModVersion) -> bool {
        self.0.matches(version.inner())
    }
}

impl fmt::Debug for ModVersionReq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ModVersionReq({})", self.0)
    }
}

impl fmt::Display for ModVersionReq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Serialize for ModVersionReq {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}

impl<'de> Deserialize<'de> for ModVersionReq {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// Canonical identity pairing a [`ModId`] with its exact [`ModVersion`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModIdentity {
    /// Globally unique mod identifier.
    pub id: ModId,
    /// Exact semantic version of the package.
    pub version: ModVersion,
}

impl ModIdentity {
    /// Constructs a new identity.
    pub const fn new(id: ModId, version: ModVersion) -> Self {
        Self { id, version }
    }
}

impl fmt::Display for ModIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.id, self.version)
    }
}
