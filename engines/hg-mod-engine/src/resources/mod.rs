//! Namespaced adapter integrating mod assets safely with `hg-resource::ResourceRegistry`.

use hg_resource::{AssetId, ResourceRegistry};

use crate::archive::{sha256_hex, validate_relative_package_path};
use crate::error::{ModError, ModResult};
use crate::identity::ModId;
use crate::package::ModPackage;
use crate::permissions::{ModCapability, ModPermissions};

/// Formats a canonical namespaced logical asset key (`mods/<mod_id>/<normalized_path>`).
///
/// Using a `mods/<mod_id>/` prefix ensures compatibility with `hg-resource`'s
/// `normalize_logical_path` (which forbids `:` to reject Windows drive letters and ADS).
pub fn namespaced_asset_key(mod_id: &ModId, package_rel_path: &str) -> ModResult<String> {
    let norm = validate_relative_package_path(package_rel_path)?;
    Ok(format!("mods/{}/{norm}", mod_id.as_str()))
}

/// Registers all assets declared by `package` into `registry` under its isolated namespace.
///
/// Enforces [`ModCapability::RegisterModAssets`], prevents overwriting protected core resources,
/// and rolls back every asset registered by this call if any subsequent registration fails.
pub fn register_package_assets(
    registry: &mut ResourceRegistry,
    package: &ModPackage,
    permissions: &ModPermissions,
) -> ModResult<Vec<AssetId>> {
    let mod_id = &package.manifest.id;
    if package.manifest.assets.is_empty() {
        return Ok(Vec::new());
    }
    permissions.require(mod_id, ModCapability::RegisterModAssets)?;

    let mut registered = Vec::with_capacity(package.manifest.assets.len());
    for decl in &package.manifest.assets {
        let key = namespaced_asset_key(mod_id, &decl.path)?;
        let norm_rel = validate_relative_package_path(&decl.path)?;
        let bytes = package
            .files
            .get(&norm_rel)
            .ok_or_else(|| ModError::ResourceError {
                mod_id: mod_id.clone(),
                message: format!("asset file missing: '{norm_rel}'"),
            })?;
        let hash = sha256_hex(bytes);
        let res = registry.insert_owned_memory(
            mod_id.as_str(),
            &key,
            decl.kind,
            bytes.clone(),
            bytes.len() as u64,
            hash,
        );
        match res {
            Ok(handle) => registered.push(handle.asset_id()),
            Err(err) => {
                // Roll back all assets registered during this failed batch.
                for id in registered {
                    let _ = registry.remove_owned(mod_id.as_str(), id);
                }
                return Err(ModError::ResourceError {
                    mod_id: mod_id.clone(),
                    message: err.to_string(),
                });
            }
        }
    }
    Ok(registered)
}

/// Checks whether `requester` is authorized to read `asset_id` in `registry`.
pub fn check_mod_asset_access(
    registry: &ResourceRegistry,
    requester: &ModId,
    permissions: &ModPermissions,
    asset_id: AssetId,
) -> ModResult<()> {
    permissions.require(requester, ModCapability::ReadDeclaredAssets)?;
    registry
        .check_access(Some(requester.as_str()), asset_id)
        .map_err(|e| ModError::ResourceError {
            mod_id: requester.clone(),
            message: e.to_string(),
        })
}

/// Removes every resource owned by `mod_id` from `registry` during unload/rollback.
pub fn unregister_mod_assets(registry: &mut ResourceRegistry, mod_id: &ModId) -> ModResult<usize> {
    registry
        .remove_by_owner(mod_id.as_str())
        .map_err(|e| ModError::ResourceError {
            mod_id: mod_id.clone(),
            message: e.to_string(),
        })
}
