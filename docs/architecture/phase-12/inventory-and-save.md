# Inventory Foundations and Save/Load Persistence

## Inventories (`InventoryManager`)

- Reuses `hg_resource::AssetId` directly as `ItemId`.
- Enforces `max_stack >= 1`, slot bounds, metadata limits (`<= 16` keys, `<= 128` bytes, no control
  characters, no secret-like keys), and ownership checks.
- `insert_atomic` and `transfer_atomic` stage full cloned containers before committing, preventing
  duplication, item loss, and partial state updates.

## Save / Load (`GameplaySaveStore`)

- Format version `1` (`.hgsave`, capped at `8 MiB`) stored in a canonicalized, non-symlink root.
- Slot names restricted to `[a-zA-Z0-9_-]` (`1..=64` bytes) and resolved via
  `hg_mod_engine::resolve_confined_path`.
- Envelope pairs serialized JSON with a SHA-256 integrity digest.
- Rejects secret-like rule keys before persisting.
- Writes atomically via temp file + rename; tampered/corrupt saves are quarantined to
  `*.hgsave.corrupt` for clean recovery.
- Supports explicit `SaveMigrator` hooks for older schema versions.
