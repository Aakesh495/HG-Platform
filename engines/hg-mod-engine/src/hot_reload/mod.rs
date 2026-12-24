//! Safe, scoped hot-reload coordination metadata and rollback records.
//!
//! Only metadata, configuration, mod-owned assets, declarative runtimes, and resettable
//! WASM modules declaring `hot_reloadable = true` may be hot-reloaded. Stateful or
//! pinned mods require a controlled restart.

use crate::error::{ModError, ModResult};
use crate::identity::{ModId, ModVersion};
use crate::package::ModPackage;

/// Diagnostic summary returned after a successful hot-reload swap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotReloadReport {
    /// Reloaded mod identifier.
    pub mod_id: ModId,
    /// Previous active version.
    pub previous_version: ModVersion,
    /// Newly activated version.
    pub new_version: ModVersion,
    /// Replaced package digest.
    pub new_digest: String,
    /// Number of old owned resources cleaned up.
    pub removed_resources: usize,
    /// Number of newly registered owned resources.
    pub registered_resources: usize,
}

/// Validates whether a replacement package is eligible for safe hot reload.
pub fn validate_hot_reload_eligibility(
    current: &ModPackage,
    replacement: &ModPackage,
) -> ModResult<()> {
    let mod_id = &current.manifest.id;
    if replacement.manifest.id != *mod_id {
        return Err(ModError::HotReloadFailed {
            mod_id: mod_id.clone(),
            reason: format!(
                "replacement mod ID '{}' does not match active mod '{mod_id}'",
                replacement.manifest.id
            ),
        });
    }
    if !current.manifest.hot_reloadable || !replacement.manifest.hot_reloadable {
        return Err(ModError::HotReloadFailed {
            mod_id: mod_id.clone(),
            reason: "mod is not marked hotReloadable; controlled restart required".to_owned(),
        });
    }
    if current.manifest.runtime != replacement.manifest.runtime {
        return Err(ModError::HotReloadFailed {
            mod_id: mod_id.clone(),
            reason: "cannot change mod runtime kind during hot reload; controlled restart required"
                .to_owned(),
        });
    }
    Ok(())
}
