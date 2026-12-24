//! Deny-by-default capability system for HG scripts with parent-mod privilege bounding.

use std::collections::BTreeSet;

use hg_mod_engine::{ModCapability, ModPermissions};
use serde::{Deserialize, Serialize};

use crate::error::{ScriptError, ScriptResult};
use crate::script::ScriptId;

/// Explicit capability tokens enforced at the `hg_script_v1` host API boundary.
///
/// The system is strictly **deny-by-default**: scripts cannot grant themselves capabilities,
/// and mod-owned scripts can **never** exceed the privileges granted to their parent mod.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptCapability {
    /// Read current simulation tick index.
    ReadTick,
    /// Read own validated [`ScriptId`].
    ReadIdentity,
    /// Emit sanitized, rate-limited host log lines.
    Log,
    /// Read own validated configuration snapshot (no secret keys).
    ReadConfig,
    /// Read own isolated persistent script storage.
    ReadStorage,
    /// Write bounded data to own isolated persistent script storage.
    WriteStorage,
    /// Subscribe to approved typed events.
    SubscribeEvents,
    /// Query existence of host-approved resource handles (read-only).
    LookupResource,
    /// Enqueue bounded deferred tasks processed after the current host call returns.
    ScheduleDeferredTask,
    /// Exchange bounded script compatibility/custom messages through approved networking hooks.
    SendScriptNetwork,
}

impl ScriptCapability {
    /// Maps a numeric guest capability ID (`hg_script_has_capability`) to a typed token.
    pub const fn from_abi_id(id: i32) -> Option<Self> {
        match id {
            1 => Some(Self::ReadTick),
            2 => Some(Self::ReadIdentity),
            3 => Some(Self::Log),
            4 => Some(Self::ReadConfig),
            5 => Some(Self::ReadStorage),
            6 => Some(Self::WriteStorage),
            7 => Some(Self::SubscribeEvents),
            8 => Some(Self::LookupResource),
            9 => Some(Self::ScheduleDeferredTask),
            10 => Some(Self::SendScriptNetwork),
            _ => None,
        }
    }

    /// Returns the required parent [`ModCapability`] that authorizes this script capability
    /// when a script belongs to an HG Mod.
    pub const fn required_mod_capability(self) -> ModCapability {
        match self {
            Self::ReadTick | Self::ReadIdentity | Self::ScheduleDeferredTask => {
                ModCapability::HostQuery
            }
            Self::Log => ModCapability::Log,
            Self::ReadConfig | Self::ReadStorage => ModCapability::ReadOwnData,
            Self::WriteStorage => ModCapability::WriteOwnData,
            Self::SubscribeEvents => ModCapability::SubscribeEvents,
            Self::LookupResource => ModCapability::ReadDeclaredAssets,
            Self::SendScriptNetwork => ModCapability::SendModNetwork,
        }
    }
}

/// Immutable granted permission set held by the host for a single script instance.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptPermissions {
    granted: BTreeSet<ScriptCapability>,
}

impl ScriptPermissions {
    /// Returns a deny-all permission set.
    pub fn deny_all() -> Self {
        Self {
            granted: BTreeSet::new(),
        }
    }

    /// Evaluates requested capabilities against host policy, failing closed if any is denied.
    pub fn from_request(
        script_id: &ScriptId,
        requested: &BTreeSet<ScriptCapability>,
        policy_allowed: &BTreeSet<ScriptCapability>,
    ) -> ScriptResult<Self> {
        for &cap in requested {
            if !policy_allowed.contains(&cap) {
                return Err(ScriptError::CapabilityForbidden {
                    script_id: script_id.clone(),
                    reason: format!("capability {cap:?} is denied by host policy"),
                });
            }
        }
        Ok(Self {
            granted: requested.clone(),
        })
    }

    /// Evaluates requested capabilities against **both** host policy and the owning mod's
    /// granted [`ModPermissions`]. A mod-owned script can never exceed its parent mod's rights.
    pub fn from_parent_mod(
        script_id: &ScriptId,
        requested: &BTreeSet<ScriptCapability>,
        parent_mod_perms: &ModPermissions,
        policy_allowed: &BTreeSet<ScriptCapability>,
    ) -> ScriptResult<Self> {
        for &cap in requested {
            if !policy_allowed.contains(&cap) {
                return Err(ScriptError::CapabilityForbidden {
                    script_id: script_id.clone(),
                    reason: format!("capability {cap:?} is denied by host policy"),
                });
            }
            let required_mod_cap = cap.required_mod_capability();
            if !parent_mod_perms.has(required_mod_cap) {
                return Err(ScriptError::CapabilityForbidden {
                    script_id: script_id.clone(),
                    reason: format!(
                        "capability {cap:?} exceeds parent mod privileges (missing {required_mod_cap:?})"
                    ),
                });
            }
        }
        Ok(Self {
            granted: requested.clone(),
        })
    }

    /// Returns `true` if `capability` is granted.
    pub fn has(&self, capability: ScriptCapability) -> bool {
        self.granted.contains(&capability)
    }

    /// Enforces `capability` at a host API boundary.
    pub fn require(&self, script_id: &ScriptId, capability: ScriptCapability) -> ScriptResult<()> {
        if self.has(capability) {
            Ok(())
        } else {
            Err(ScriptError::PermissionDenied {
                script_id: script_id.clone(),
                capability,
            })
        }
    }

    /// Returns the granted capabilities in deterministic sorted order.
    pub fn granted(&self) -> &BTreeSet<ScriptCapability> {
        &self.granted
    }
}
