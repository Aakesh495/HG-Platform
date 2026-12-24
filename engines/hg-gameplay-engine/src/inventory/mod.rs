//! Generic inventory foundations reusing `hg_resource::AssetId` for item identity.
//!
//! Guarantees atomic transfers, stack limits, ownership checks, metadata validation,
//! and zero partial state updates on failure.

use std::collections::BTreeMap;
use std::fmt;

use hg_resource::AssetId;
use serde::{Deserialize, Serialize};

use crate::error::{GameplayError, GameplayResult};
use crate::player::PlayerId;

/// Item identity reuses the existing deterministic `hg_resource::AssetId` — zero duplicate ID system.
pub type ItemId = AssetId;

/// Maximum metadata entries allowed per item stack.
pub const MAX_ITEM_METADATA_KEYS: usize = 16;
/// Maximum UTF-8 bytes per metadata key or value.
pub const MAX_ITEM_METADATA_BYTES: usize = 128;

/// Strongly typed unique inventory container identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct InventoryId(pub u64);

impl fmt::Display for InventoryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "inventory:{}", self.0)
    }
}

/// Definition describing an item's stacking limits and validation bounds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemDefinition {
    /// Canonical item resource ID.
    pub id: ItemId,
    /// Human-readable label.
    pub display_name: String,
    /// Maximum quantity allowed per single slot (`>= 1`).
    pub max_stack: u32,
}

/// Single validated item stack occupying an inventory slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemStack {
    /// Item identity.
    pub item_id: ItemId,
    /// Positive item quantity (`1..=max_stack`).
    pub quantity: u32,
    /// Optional bounded string metadata (no control chars, no secrets).
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

impl ItemStack {
    /// Validates quantity and metadata safety bounds.
    pub fn validate(&self, max_stack: u32, inv_id: InventoryId) -> GameplayResult<()> {
        if self.quantity == 0 || self.quantity > max_stack {
            return Err(GameplayError::InventoryError {
                inventory_id: inv_id,
                message: format!(
                    "item quantity {} out of allowed range 1..={max_stack}",
                    self.quantity
                ),
            });
        }
        if self.metadata.len() > MAX_ITEM_METADATA_KEYS {
            return Err(GameplayError::InventoryError {
                inventory_id: inv_id,
                message: format!("metadata exceeds {MAX_ITEM_METADATA_KEYS} keys"),
            });
        }
        for (k, v) in &self.metadata {
            if k.is_empty()
                || k.len() > MAX_ITEM_METADATA_BYTES
                || v.len() > MAX_ITEM_METADATA_BYTES
                || k.chars().any(char::is_control)
                || v.chars().any(char::is_control)
            {
                return Err(GameplayError::InventoryError {
                    inventory_id: inv_id,
                    message: format!("invalid item metadata entry '{k}'"),
                });
            }
            let lower = k.to_ascii_lowercase();
            if ["password", "secret", "token", "private_key", "api_key"]
                .iter()
                .any(|bad| lower.contains(bad))
            {
                return Err(GameplayError::InventoryError {
                    inventory_id: inv_id,
                    message: format!("secret-like metadata key '{k}' is forbidden"),
                });
            }
        }
        Ok(())
    }

    fn can_merge_with(&self, other: &Self) -> bool {
        self.item_id == other.item_id && self.metadata == other.metadata
    }
}

/// Versioned serializable snapshot of a single inventory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InventorySnapshot {
    /// Inventory ID.
    pub id: InventoryId,
    /// Owner player ID (if owned).
    pub owner: Option<PlayerId>,
    /// Monotonic version counter incremented on each committed mutation.
    pub version: u64,
    /// Slot contents.
    pub slots: Vec<Option<ItemStack>>,
}

/// Fixed-capacity slot-based inventory container with atomic transaction semantics.
#[derive(Debug, Clone)]
pub struct Inventory {
    id: InventoryId,
    owner: Option<PlayerId>,
    version: u64,
    slots: Vec<Option<ItemStack>>,
}

impl Inventory {
    /// Creates an empty inventory with `capacity` slots (`>= 1`).
    pub fn new(id: InventoryId, owner: Option<PlayerId>, capacity: usize) -> Self {
        Self {
            id,
            owner,
            version: 1,
            slots: vec![None; capacity.max(1)],
        }
    }

    /// Inventory ID.
    pub const fn id(&self) -> InventoryId {
        self.id
    }

    /// Optional owning player.
    pub const fn owner(&self) -> Option<PlayerId> {
        self.owner
    }

    /// Current monotonic mutation version.
    pub const fn version(&self) -> u64 {
        self.version
    }

    /// Total slot capacity.
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// Immutable access to a slot.
    pub fn slot(&self, idx: usize) -> Option<&ItemStack> {
        self.slots.get(idx).and_then(|s| s.as_ref())
    }

    /// Enforces ownership if the inventory has an assigned owner.
    pub fn check_owner(&self, actor: PlayerId) -> GameplayResult<()> {
        if let Some(owner) = self.owner {
            if owner != actor {
                return Err(GameplayError::OwnershipDenied {
                    actor: actor.to_string(),
                    reason: format!("inventory '{}' is owned by '{owner}'", self.id),
                });
            }
        }
        Ok(())
    }

    /// Atomically inserts `stack` (merges onto compatible stacks first, then empty slots).
    ///
    /// Leaves the inventory completely untouched if capacity is insufficient.
    pub fn insert_atomic(&mut self, stack: ItemStack, max_stack: u32) -> GameplayResult<()> {
        stack.validate(max_stack, self.id)?;
        let mut staged = self.slots.clone();
        let mut remaining = stack.quantity;

        // 1. Merge into compatible existing stacks.
        for slot in staged.iter_mut().flatten() {
            if remaining == 0 {
                break;
            }
            if slot.can_merge_with(&stack) && slot.quantity < max_stack {
                let take = remaining.min(max_stack - slot.quantity);
                slot.quantity += take;
                remaining -= take;
            }
        }
        // 2. Fill empty slots.
        for slot in staged.iter_mut() {
            if remaining == 0 {
                break;
            }
            if slot.is_none() {
                let take = remaining.min(max_stack);
                *slot = Some(ItemStack {
                    item_id: stack.item_id,
                    quantity: take,
                    metadata: stack.metadata.clone(),
                });
                remaining -= take;
            }
        }

        if remaining > 0 {
            return Err(GameplayError::InventoryError {
                inventory_id: self.id,
                message: format!("insufficient capacity ({remaining} items could not fit)"),
            });
        }
        self.slots = staged;
        self.version = self.version.saturating_add(1);
        Ok(())
    }

    /// Removes `quantity` from `slot_idx` atomically, returning the removed stack.
    pub fn remove_from_slot(
        &mut self,
        slot_idx: usize,
        quantity: u32,
    ) -> GameplayResult<ItemStack> {
        if quantity == 0 {
            return Err(GameplayError::InventoryError {
                inventory_id: self.id,
                message: "remove quantity must be > 0".to_owned(),
            });
        }
        let slot = self
            .slots
            .get_mut(slot_idx)
            .ok_or_else(|| GameplayError::InventoryError {
                inventory_id: self.id,
                message: format!("slot index {slot_idx} out of bounds"),
            })?;
        let existing = slot.as_mut().ok_or_else(|| GameplayError::InventoryError {
            inventory_id: self.id,
            message: format!("slot {slot_idx} is empty"),
        })?;
        if existing.quantity < quantity {
            return Err(GameplayError::InventoryError {
                inventory_id: self.id,
                message: format!(
                    "slot {slot_idx} holds {}, cannot remove {quantity}",
                    existing.quantity
                ),
            });
        }
        let removed = ItemStack {
            item_id: existing.item_id,
            quantity,
            metadata: existing.metadata.clone(),
        };
        if existing.quantity == quantity {
            *slot = None;
        } else {
            existing.quantity -= quantity;
        }
        self.version = self.version.saturating_add(1);
        Ok(removed)
    }

    /// Produces a versioned snapshot.
    pub fn snapshot(&self) -> InventorySnapshot {
        InventorySnapshot {
            id: self.id,
            owner: self.owner,
            version: self.version,
            slots: self.slots.clone(),
        }
    }

    /// Total quantity of `item_id` held across all slots.
    pub fn total_quantity(&self, item_id: ItemId) -> u64 {
        self.slots
            .iter()
            .flatten()
            .filter(|s| s.item_id == item_id)
            .map(|s| u64::from(s.quantity))
            .sum()
    }
}

/// Manages item definitions, inventories, and atomic cross-inventory transfers.
#[derive(Debug, Default)]
pub struct InventoryManager {
    definitions: BTreeMap<ItemId, ItemDefinition>,
    inventories: BTreeMap<InventoryId, Inventory>,
    tx_failures: u64,
}

impl InventoryManager {
    /// Creates an empty inventory manager.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an [`ItemDefinition`] (`max_stack >= 1`).
    pub fn register_item(&mut self, def: ItemDefinition) -> GameplayResult<()> {
        if def.max_stack == 0 {
            return Err(GameplayError::InvalidConfig {
                field: "max_stack",
                message: "item max_stack must be >= 1".to_owned(),
            });
        }
        if self.definitions.contains_key(&def.id) {
            return Err(GameplayError::InvalidConfig {
                field: "item_id",
                message: format!("duplicate item definition '{}'", def.id),
            });
        }
        self.definitions.insert(def.id, def);
        Ok(())
    }

    /// Creates a new inventory container.
    pub fn create_inventory(
        &mut self,
        id: InventoryId,
        owner: Option<PlayerId>,
        capacity: usize,
    ) -> GameplayResult<()> {
        if self.inventories.contains_key(&id) {
            return Err(GameplayError::InventoryError {
                inventory_id: id,
                message: "duplicate inventory id".to_owned(),
            });
        }
        self.inventories
            .insert(id, Inventory::new(id, owner, capacity));
        Ok(())
    }

    /// Immutable inventory lookup.
    pub fn get(&self, id: InventoryId) -> Option<&Inventory> {
        self.inventories.get(&id)
    }

    /// Inserts an item stack using the registered item definition's `max_stack`.
    pub fn insert_checked(
        &mut self,
        actor: PlayerId,
        inv_id: InventoryId,
        stack: ItemStack,
    ) -> GameplayResult<()> {
        let Some(def) = self.definitions.get(&stack.item_id) else {
            self.tx_failures += 1;
            return Err(GameplayError::InventoryError {
                inventory_id: inv_id,
                message: format!("unregistered item id '{}'", stack.item_id),
            });
        };
        let max_stack = def.max_stack;
        let inv =
            self.inventories
                .get_mut(&inv_id)
                .ok_or_else(|| GameplayError::InventoryError {
                    inventory_id: inv_id,
                    message: "inventory not found".to_owned(),
                })?;
        if let Err(e) = inv.check_owner(actor) {
            self.tx_failures += 1;
            return Err(e);
        }
        if let Err(e) = inv.insert_atomic(stack, max_stack) {
            self.tx_failures += 1;
            return Err(e);
        }
        Ok(())
    }

    /// Atomically transfers `quantity` from `(from_id, from_slot)` to `to_id`.
    ///
    /// Guarantees conservation of items (zero duplication, zero loss) and zero partial updates
    /// even when `to_id` is full or `actor` lacks ownership.
    pub fn transfer_atomic(
        &mut self,
        actor: PlayerId,
        from_id: InventoryId,
        from_slot: usize,
        to_id: InventoryId,
        quantity: u32,
    ) -> GameplayResult<()> {
        if from_id == to_id {
            self.tx_failures += 1;
            return Err(GameplayError::InventoryError {
                inventory_id: from_id,
                message: "cannot transfer inventory onto itself".to_owned(),
            });
        }
        // Snapshot both containers so any error rolls back cleanly with zero mutation.
        let from_clone = match self.inventories.get(&from_id) {
            Some(inv) => inv.clone(),
            None => {
                self.tx_failures += 1;
                return Err(GameplayError::InventoryError {
                    inventory_id: from_id,
                    message: "source inventory not found".to_owned(),
                });
            }
        };
        let to_clone = match self.inventories.get(&to_id) {
            Some(inv) => inv.clone(),
            None => {
                self.tx_failures += 1;
                return Err(GameplayError::InventoryError {
                    inventory_id: to_id,
                    message: "destination inventory not found".to_owned(),
                });
            }
        };
        if let Err(e) = from_clone.check_owner(actor) {
            self.tx_failures += 1;
            return Err(e);
        }
        if let Err(e) = to_clone.check_owner(actor) {
            self.tx_failures += 1;
            return Err(e);
        }

        let mut staged_from = from_clone;
        let mut staged_to = to_clone;
        let removed = match staged_from.remove_from_slot(from_slot, quantity) {
            Ok(r) => r,
            Err(e) => {
                self.tx_failures += 1;
                return Err(e);
            }
        };
        let max_stack = match self.definitions.get(&removed.item_id) {
            Some(def) => def.max_stack,
            None => {
                self.tx_failures += 1;
                return Err(GameplayError::InventoryError {
                    inventory_id: from_id,
                    message: "unregistered item definition".to_owned(),
                });
            }
        };
        if let Err(e) = staged_to.insert_atomic(removed, max_stack) {
            self.tx_failures += 1;
            return Err(e);
        }

        self.inventories.insert(from_id, staged_from);
        self.inventories.insert(to_id, staged_to);
        Ok(())
    }

    /// Total registered inventories.
    pub fn len(&self) -> usize {
        self.inventories.len()
    }

    /// Returns `true` if no inventories exist.
    pub fn is_empty(&self) -> bool {
        self.inventories.is_empty()
    }

    /// Total failed inventory transactions.
    pub const fn transaction_failures(&self) -> u64 {
        self.tx_failures
    }

    /// Deterministic snapshot of all inventories.
    pub fn snapshot(&self) -> Vec<InventorySnapshot> {
        self.inventories.values().map(Inventory::snapshot).collect()
    }
}
