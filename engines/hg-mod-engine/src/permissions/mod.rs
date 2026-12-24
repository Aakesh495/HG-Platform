//! Deny-by-default capability-based permission system enforced at the host boundary.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::error::{ModError, ModResult};
use crate::identity::ModId;

/// Explicit capability token that a mod may declare and request from the host.
///
/// The system is strictly **deny-by-default**: declaring a capability in a manifest never
/// automatically bypasses host policy (`ModEngineConfig::allowed_capabilities`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModCapability {
    /// Read files inside the mod's own isolated private storage directory.
    ReadOwnData,
    /// Write bounded files inside the mod's own isolated private storage directory.
    WriteOwnData,
    /// Read assets declared in this mod's manifest under its namespace.
    ReadDeclaredAssets,
    /// Register assets under this mod's own namespace in the HG Resource Engine.
    RegisterModAssets,
    /// Subscribe to approved typed host events.
    SubscribeEvents,
    /// Emit rate-limited, sanitized log messages through the host logger.
    Log,
    /// Exchange bounded mod-compatibility/custom payload messages through approved channels.
    SendModNetwork,
    /// Query read-only, non-sensitive host metadata (e.g., engine/API version, tick counter).
    HostQuery,
}

/// Immutable granted permission set owned by the host for a single mod instance.
///
/// Mods cannot mutate this struct or grant themselves additional capabilities.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModPermissions {
    granted: BTreeSet<ModCapability>,
}

impl ModPermissions {
    /// Creates an empty deny-all permission set.
    pub fn deny_all() -> Self {
        Self {
            granted: BTreeSet::new(),
        }
    }

    /// Evaluates `requested` capabilities against host `policy_allowed`, failing closed if
    /// any requested capability is not approved by the host.
    pub fn from_request(
        mod_id: &ModId,
        requested: &BTreeSet<ModCapability>,
        policy_allowed: &BTreeSet<ModCapability>,
    ) -> ModResult<Self> {
        for &cap in requested {
            if !policy_allowed.contains(&cap) {
                return Err(ModError::CapabilityForbidden {
                    mod_id: mod_id.clone(),
                    reason: format!("capability {cap:?} is denied by host policy"),
                });
            }
        }
        Ok(Self {
            granted: requested.clone(),
        })
    }

    /// Returns `true` if `capability` is granted.
    pub fn has(&self, capability: ModCapability) -> bool {
        self.granted.contains(&capability)
    }

    /// Enforces `capability` at a host API boundary, returning [`ModError::PermissionDenied`]
    /// if missing.
    pub fn require(&self, mod_id: &ModId, capability: ModCapability) -> ModResult<()> {
        if self.has(capability) {
            Ok(())
        } else {
            Err(ModError::PermissionDenied {
                mod_id: mod_id.clone(),
                capability,
            })
        }
    }

    /// Returns all granted capabilities in deterministic sorted order.
    pub fn granted(&self) -> &BTreeSet<ModCapability> {
        &self.granted
    }
}
