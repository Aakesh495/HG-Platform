//! Controlled hot-reload validation and reporting for scripts.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::error::{ScriptError, ScriptResult};
use crate::manifest::ScriptManifest;
use crate::script::{ScriptId, ScriptLifecycleState, ScriptVersion};

/// Summary returned after a successful controlled script hot reload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptReloadReport {
    /// Reloaded script identifier.
    pub script_id: ScriptId,
    /// Previous semantic version.
    pub previous_version: ScriptVersion,
    /// Newly activated semantic version.
    pub new_version: ScriptVersion,
    /// SHA-256 hex digest of the replacement module.
    pub new_module_digest: String,
    /// Whether existing configuration was preserved across the reload.
    pub config_preserved: bool,
    /// Number of queued stale tasks cancelled for the previous instance.
    pub cancelled_tasks: usize,
}

/// Validates whether `replacement` may safely hot-reload an existing script instance.
pub fn validate_script_reload(
    current_state: ScriptLifecycleState,
    current: &ScriptManifest,
    replacement: &ScriptManifest,
    pinned_resources: &BTreeSet<String>,
) -> ScriptResult<()> {
    if !matches!(
        current_state,
        ScriptLifecycleState::Active | ScriptLifecycleState::Suspended
    ) {
        return Err(ScriptError::HotReloadFailed {
            script_id: replacement.id.clone(),
            reason: format!(
                "script must be Active or Suspended to hot reload (state: {current_state:?})"
            ),
        });
    }
    if current.id != replacement.id {
        return Err(ScriptError::HotReloadFailed {
            script_id: replacement.id.clone(),
            reason: format!(
                "replacement script id '{}' does not match active '{}'",
                replacement.id, current.id
            ),
        });
    }
    if !current.hot_reloadable || !replacement.hot_reloadable {
        return Err(ScriptError::HotReloadFailed {
            script_id: replacement.id.clone(),
            reason: "script does not opt into hotReloadable: true".to_owned(),
        });
    }
    if current.runtime != replacement.runtime {
        return Err(ScriptError::HotReloadFailed {
            script_id: replacement.id.clone(),
            reason: "cannot switch script runtime backend during hot reload".to_owned(),
        });
    }
    for res in &current.resource_dependencies {
        if pinned_resources.contains(res) && !replacement.resource_dependencies.contains(res) {
            return Err(ScriptError::HotReloadFailed {
                script_id: replacement.id.clone(),
                reason: format!("cannot hot reload while pinned resource '{res}' would be dropped"),
            });
        }
    }
    Ok(())
}
