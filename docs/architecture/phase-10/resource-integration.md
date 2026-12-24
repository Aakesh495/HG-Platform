# HG Resource Engine Integration

## Additive Backward-Compatible Changes (`engines/hg-resource`)

- Added `ResourceError::ProtectedResource(AssetId)` and `ResourceError::OwnershipViolation { asset_id, requester }`.
- Added optional `owner: Option<String>` and `protected: bool` to `ResourceSlot` (default `None`/`false`).
- Added additive methods on `ResourceRegistry`: `register_protected_asset`, `register_owned_asset`, `insert_owned_memory`, `owner_of`, `is_protected`, `assets_owned_by`, `check_access`, `remove_owned`, `remove_by_owner`.
- All existing `hg-resource` APIs and tests remain intact and unchanged in behavior.

## Mod Engine Adapter (`engines/hg-mod-engine/src/resources/mod.rs`)

- Namespaces mod assets under `mods/<mod_id>/<normalized_path>` (compatible with `hg-resource`'s `normalize_logical_path`, which forbids `:` to block drive letters/ADS).
- Rejects overwriting protected core assets or another mod's owned assets.
- Rolls back every asset registered in a batch if any single registration fails.
- Cleans up owned registrations atomically via `remove_by_owner` on mod unload (fails cleanly if any asset is still pinned).
