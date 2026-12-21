//! Type-safe generational resource registry with explicit ownership and ref-tracking.
//!
//! Implements the design in `docs/architecture/phase-2/RESOURCE_MANAGEMENT.md`:
//! - [`ResourceId<T>`] prevents ABA stale-handle bugs and cross-type handle confusion.
//! - Manual `Clone`, `Copy`, `PartialEq`, `Eq`, `Hash`, `Debug` impls avoid leaking
//!   trait bounds onto `T`; `PhantomData<fn() -> T>` keeps handles `Send + Sync`.
//! - Safe `Vec` slot indexing only (`#![forbid(unsafe_code)]`).
//! - Capacity and duplicate-key checks occur **before** reserving memory via
//!   [`ResourceBudget`], preventing leaked reservations.
//! - `acquire` / `release` reference tracking protects pinned resources from removal.
//!
//! Note: [`ResourceMeta::kind`] uses owned `String` (rather than `&'static str`) so
//! `ResourceMeta` supports full `serde::Serialize` + `serde::Deserialize` cleanly
//! for diagnostic snapshots and IPC without leaking memory.

use std::collections::HashMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

use serde::{Deserialize, Serialize};

use crate::error::{EngineError, EngineResult};
use crate::subsystem::SubsystemId;

/// Abstraction over byte-budget accounting used by [`ResourceStore`].
///
/// Implemented by `MemoryBudgetManager` (Phase 2.7) and lightweight test budgets.
pub trait ResourceBudget {
    /// Reserves `bytes` under `subsystem`, failing if a hard limit would be exceeded.
    fn try_reserve_bytes(&self, subsystem: SubsystemId, bytes: u64) -> EngineResult<()>;

    /// Releases previously reserved `bytes` under `subsystem`.
    fn release_bytes(&self, subsystem: SubsystemId, bytes: u64);
}

/// Zero-overhead no-op budget used when memory tracking is not attached.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopBudget;

impl ResourceBudget for NoopBudget {
    fn try_reserve_bytes(&self, _subsystem: SubsystemId, _bytes: u64) -> EngineResult<()> {
        Ok(())
    }

    fn release_bytes(&self, _subsystem: SubsystemId, _bytes: u64) {}
}

/// Strongly typed generational handle referencing an entry inside a [`ResourceStore<T>`].
///
/// Generation `0` is reserved as invalid; live entries always have `generation >= 1`.
pub struct ResourceId<T> {
    slot: u32,
    generation: u32,
    _marker: PhantomData<fn() -> T>,
}

impl<T> ResourceId<T> {
    /// Creates a handle from raw `(slot, generation)` values.
    pub const fn from_raw(slot: u32, generation: u32) -> Self {
        Self {
            slot,
            generation,
            _marker: PhantomData,
        }
    }

    /// Returns the slot index.
    pub const fn slot(self) -> u32 {
        self.slot
    }

    /// Returns the generation counter.
    pub const fn generation(self) -> u32 {
        self.generation
    }

    /// Returns `(slot, generation)`.
    pub const fn raw(self) -> (u32, u32) {
        (self.slot, self.generation)
    }
}

impl<T> Clone for ResourceId<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for ResourceId<T> {}

impl<T> PartialEq for ResourceId<T> {
    fn eq(&self, other: &Self) -> bool {
        self.slot == other.slot && self.generation == other.generation
    }
}

impl<T> Eq for ResourceId<T> {}

impl<T> Hash for ResourceId<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.slot.hash(state);
        self.generation.hash(state);
    }
}

impl<T> fmt::Debug for ResourceId<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResourceId")
            .field("slot", &self.slot)
            .field("generation", &self.generation)
            .finish()
    }
}

/// Lifecycle state of an entry managed by [`ResourceStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourceState {
    /// Inserted into the store, awaiting validation.
    Registered,
    /// Validated and ready to be acquired.
    Validated,
    /// Actively pinned by one or more callers (`ref_count >= 1`).
    Active,
    /// Validation hook returned an error.
    Failed,
    /// Undergoing removal/drain.
    Unloading,
}

/// Metadata tracked alongside each resource entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMeta {
    /// Optional logical lookup key (empty string if unnamed).
    pub key: String,
    /// Category label (for example `"texture"`, `"mesh"`, `"audio"`).
    pub kind: String,
    /// Current lifecycle state.
    pub state: ResourceState,
    /// Declared memory footprint accounted against [`ResourceBudget`].
    pub size_bytes: u64,
    /// Active borrow/lease pin count.
    pub ref_count: u32,
    /// Tick index when the resource was registered.
    pub created_tick: u64,
    /// Tick index when the resource was most recently acquired.
    pub last_access_tick: u64,
}

/// Optional validation hook implemented for resource types.
pub trait ResourceValidator<T>: Send + Sync {
    /// Validates `value` against invariants, returning an error message on failure.
    fn validate(&self, value: &T, meta: &ResourceMeta) -> Result<(), String>;
}

/// Serializable statistics snapshot for a [`ResourceStore`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceStoreStats {
    /// Owning subsystem name.
    pub subsystem: String,
    /// Number of currently live entries.
    pub live_entries: usize,
    /// Configured maximum entry capacity.
    pub max_entries: usize,
    /// Sum of `size_bytes` across all live entries.
    pub total_bytes: u64,
    /// Number of currently pinned entries (`ref_count > 0`).
    pub pinned_entries: usize,
    /// Number of entries in [`ResourceState::Failed`].
    pub failed_entries: usize,
    /// Cumulative registrations performed.
    pub total_registrations: u64,
    /// Cumulative removals/drains performed.
    pub total_removals: u64,
}

struct ResourceEntry<T> {
    value: T,
    meta: ResourceMeta,
}

struct Slot<T> {
    generation: u32,
    entry: Option<ResourceEntry<T>>,
}

/// Owning, bounded, generationally indexed store for resources of type `T`.
pub struct ResourceStore<T> {
    slots: Vec<Slot<T>>,
    free_list: Vec<u32>,
    keys: HashMap<String, ResourceId<T>>,
    live_entries: usize,
    total_bytes: u64,
    total_registrations: u64,
    total_removals: u64,
    max_entries: usize,
    subsystem: SubsystemId,
}

impl<T: Send + Sync + 'static> ResourceStore<T> {
    /// Creates an empty bounded resource store attributed to `subsystem`.
    pub fn new(subsystem: SubsystemId, max_entries: usize) -> Self {
        Self {
            slots: Vec::new(),
            free_list: Vec::new(),
            keys: HashMap::new(),
            live_entries: 0,
            total_bytes: 0,
            total_registrations: 0,
            total_removals: 0,
            max_entries,
            subsystem,
        }
    }

    /// Returns the owning subsystem identifier.
    pub fn subsystem(&self) -> SubsystemId {
        self.subsystem
    }

    /// Returns the number of live entries currently stored.
    pub fn len(&self) -> usize {
        self.live_entries
    }

    /// Returns `true` if there are no live entries.
    pub fn is_empty(&self) -> bool {
        self.live_entries == 0
    }

    /// Registers a new resource after checking capacity, duplicate keys, and `budget`.
    pub fn register(
        &mut self,
        key: Option<String>,
        kind: impl Into<String>,
        value: T,
        size_bytes: u64,
        tick: u64,
        budget: &dyn ResourceBudget,
    ) -> EngineResult<ResourceId<T>> {
        if self.live_entries >= self.max_entries {
            return Err(EngineError::ResourceCapacityExceeded {
                subsystem: self.subsystem,
                capacity: self.max_entries,
            });
        }

        if let Some(ref k) = key {
            if self.keys.contains_key(k) {
                return Err(EngineError::DuplicateResourceKey {
                    subsystem: self.subsystem,
                    key: k.clone(),
                });
            }
        }

        // Reserve memory budget BEFORE mutating slots or keys.
        budget.try_reserve_bytes(self.subsystem, size_bytes)?;

        let key_str = key.clone().unwrap_or_default();
        let entry = ResourceEntry {
            value,
            meta: ResourceMeta {
                key: key_str,
                kind: kind.into(),
                state: ResourceState::Registered,
                size_bytes,
                ref_count: 0,
                created_tick: tick,
                last_access_tick: tick,
            },
        };

        let id = if let Some(slot_idx) = self.free_list.pop() {
            let slot = &mut self.slots[slot_idx as usize];
            slot.entry = Some(entry);
            ResourceId::from_raw(slot_idx, slot.generation)
        } else {
            let Ok(slot_idx) = u32::try_from(self.slots.len()) else {
                budget.release_bytes(self.subsystem, size_bytes);
                return Err(EngineError::ResourceCapacityExceeded {
                    subsystem: self.subsystem,
                    capacity: self.max_entries,
                });
            };
            self.slots.push(Slot {
                generation: 1,
                entry: Some(entry),
            });
            ResourceId::from_raw(slot_idx, 1)
        };

        if let Some(k) = key {
            self.keys.insert(k, id);
        }
        self.live_entries += 1;
        self.total_bytes = self.total_bytes.saturating_add(size_bytes);
        self.total_registrations = self.total_registrations.saturating_add(1);
        Ok(id)
    }

    /// Looks up a live handle by logical key.
    pub fn lookup_by_key(&self, key: &str) -> Option<ResourceId<T>> {
        self.keys.get(key).copied()
    }

    /// Returns an immutable reference to the resource if `id` is live and matches generation.
    pub fn get(&self, id: ResourceId<T>) -> Option<&T> {
        self.entry(id).map(|e| &e.value)
    }

    /// Returns a mutable reference to the resource if `id` is live and matches generation.
    pub fn get_mut(&mut self, id: ResourceId<T>) -> Option<&mut T> {
        self.entry_mut(id).map(|e| &mut e.value)
    }

    /// Returns metadata for a live resource handle.
    pub fn meta(&self, id: ResourceId<T>) -> Option<&ResourceMeta> {
        self.entry(id).map(|e| &e.meta)
    }

    /// Validates a resource using `validator`, transitioning to `Validated` or `Failed`.
    pub fn validate<V: ResourceValidator<T>>(
        &mut self,
        id: ResourceId<T>,
        validator: &V,
    ) -> EngineResult<()> {
        let entry = self.entry_mut(id).ok_or_else(|| invalid_handle_error(id))?;
        match validator.validate(&entry.value, &entry.meta) {
            Ok(()) => {
                entry.meta.state = ResourceState::Validated;
                Ok(())
            }
            Err(message) => {
                entry.meta.state = ResourceState::Failed;
                Err(EngineError::ResourceValidationFailed {
                    key: entry.meta.key.clone(),
                    message,
                })
            }
        }
    }

    /// Pins a `Validated` or `Active` resource, incrementing `ref_count` safely.
    pub fn acquire(&mut self, id: ResourceId<T>, tick: u64) -> EngineResult<()> {
        let entry = self.entry_mut(id).ok_or_else(|| invalid_handle_error(id))?;
        if !matches!(
            entry.meta.state,
            ResourceState::Validated | ResourceState::Active
        ) {
            return Err(EngineError::InvalidResourceState {
                message: format!(
                    "cannot acquire resource '{}' in state {:?}",
                    entry.meta.key, entry.meta.state
                ),
            });
        }
        let next = entry.meta.ref_count.checked_add(1).ok_or_else(|| {
            EngineError::InvalidResourceState {
                message: "resource ref_count overflow".to_owned(),
            }
        })?;
        entry.meta.ref_count = next;
        entry.meta.state = ResourceState::Active;
        entry.meta.last_access_tick = tick;
        Ok(())
    }

    /// Releases one pin on an active resource, returning the updated `ref_count`.
    ///
    /// Transitions from `Active` back to `Validated` when `ref_count` reaches `0`.
    pub fn release(&mut self, id: ResourceId<T>) -> EngineResult<u32> {
        let entry = self.entry_mut(id).ok_or_else(|| invalid_handle_error(id))?;
        let next = entry.meta.ref_count.checked_sub(1).ok_or_else(|| {
            EngineError::InvalidResourceState {
                message: format!(
                    "cannot release unpinned resource '{}' (ref_count = 0)",
                    entry.meta.key
                ),
            }
        })?;
        entry.meta.ref_count = next;
        if next == 0 && entry.meta.state == ResourceState::Active {
            entry.meta.state = ResourceState::Validated;
        }
        Ok(next)
    }

    /// Removes an unpinned resource, bumps its slot generation, cleans up any key,
    /// and returns its reserved bytes to `budget`.
    pub fn remove(&mut self, id: ResourceId<T>, budget: &dyn ResourceBudget) -> EngineResult<T> {
        if id.generation == 0 {
            return Err(invalid_handle_error(id));
        }
        let Some(slot) = self.slots.get_mut(id.slot as usize) else {
            return Err(invalid_handle_error(id));
        };
        if slot.generation != id.generation {
            return Err(invalid_handle_error(id));
        }
        let Some(ref entry) = slot.entry else {
            return Err(invalid_handle_error(id));
        };
        if entry.meta.ref_count > 0 {
            return Err(EngineError::ResourceInUse {
                key: entry.meta.key.clone(),
                ref_count: entry.meta.ref_count,
            });
        }

        let mut removed = slot.entry.take().expect("checked entry is Some");
        removed.meta.state = ResourceState::Unloading;
        slot.generation = next_generation(slot.generation);
        self.free_list.push(id.slot);

        if !removed.meta.key.is_empty() {
            self.keys.remove(&removed.meta.key);
        }
        self.live_entries = self.live_entries.saturating_sub(1);
        self.total_bytes = self.total_bytes.saturating_sub(removed.meta.size_bytes);
        self.total_removals = self.total_removals.saturating_add(1);
        budget.release_bytes(self.subsystem, removed.meta.size_bytes);

        Ok(removed.value)
    }

    /// Drains all entries unconditionally during engine shutdown, releasing all bytes to `budget`.
    pub fn force_drain(&mut self, budget: &dyn ResourceBudget) -> usize {
        let mut drained = 0usize;
        let mut released_bytes = 0u64;
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            if let Some(entry) = slot.entry.take() {
                slot.generation = next_generation(slot.generation);
                self.free_list.push(idx as u32);
                released_bytes = released_bytes.saturating_add(entry.meta.size_bytes);
                drained += 1;
            }
        }
        self.keys.clear();
        self.live_entries = 0;
        self.total_bytes = 0;
        self.total_removals = self.total_removals.saturating_add(drained as u64);
        if released_bytes > 0 {
            budget.release_bytes(self.subsystem, released_bytes);
        }
        drained
    }

    /// Returns a serializable snapshot of store statistics.
    pub fn stats(&self) -> ResourceStoreStats {
        let mut pinned_entries = 0usize;
        let mut failed_entries = 0usize;
        for slot in &self.slots {
            if let Some(ref entry) = slot.entry {
                if entry.meta.ref_count > 0 {
                    pinned_entries += 1;
                }
                if entry.meta.state == ResourceState::Failed {
                    failed_entries += 1;
                }
            }
        }

        ResourceStoreStats {
            subsystem: self.subsystem.as_str().to_owned(),
            live_entries: self.live_entries,
            max_entries: self.max_entries,
            total_bytes: self.total_bytes,
            pinned_entries,
            failed_entries,
            total_registrations: self.total_registrations,
            total_removals: self.total_removals,
        }
    }

    fn entry(&self, id: ResourceId<T>) -> Option<&ResourceEntry<T>> {
        if id.generation == 0 {
            return None;
        }
        let slot = self.slots.get(id.slot as usize)?;
        if slot.generation != id.generation {
            return None;
        }
        slot.entry.as_ref()
    }

    fn entry_mut(&mut self, id: ResourceId<T>) -> Option<&mut ResourceEntry<T>> {
        if id.generation == 0 {
            return None;
        }
        let slot = self.slots.get_mut(id.slot as usize)?;
        if slot.generation != id.generation {
            return None;
        }
        slot.entry.as_mut()
    }
}

fn next_generation(current: u32) -> u32 {
    let next = current.wrapping_add(1);
    if next == 0 {
        1
    } else {
        next
    }
}

fn invalid_handle_error<T>(id: ResourceId<T>) -> EngineError {
    EngineError::InvalidResourceHandle {
        slot: id.slot,
        generation: id.generation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    const SUB_ASSETS: SubsystemId = SubsystemId::new("assets");

    #[derive(Default)]
    struct TestBudget {
        used: AtomicU64,
        limit: u64,
    }

    impl TestBudget {
        fn with_limit(limit: u64) -> Self {
            Self {
                used: AtomicU64::new(0),
                limit,
            }
        }
        fn used(&self) -> u64 {
            self.used.load(Ordering::Relaxed)
        }
    }

    impl ResourceBudget for TestBudget {
        fn try_reserve_bytes(&self, _subsystem: SubsystemId, bytes: u64) -> EngineResult<()> {
            let cur = self.used.load(Ordering::Relaxed);
            if cur.saturating_add(bytes) > self.limit {
                return Err(EngineError::Failed {
                    message: "budget exceeded".to_owned(),
                });
            }
            self.used.fetch_add(bytes, Ordering::Relaxed);
            Ok(())
        }
        fn release_bytes(&self, _subsystem: SubsystemId, bytes: u64) {
            self.used.fetch_sub(bytes, Ordering::Relaxed);
        }
    }

    struct NonEmptyValidator;
    impl ResourceValidator<String> for NonEmptyValidator {
        fn validate(&self, value: &String, _meta: &ResourceMeta) -> Result<(), String> {
            if value.is_empty() {
                Err("empty payload".to_owned())
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn register_lookup_remove_and_stale_handle_rejection() {
        let budget = TestBudget::with_limit(1024);
        let mut store = ResourceStore::<String>::new(SUB_ASSETS, 4);

        let id1 = store
            .register(
                Some("tex/grass".into()),
                "texture",
                "png".into(),
                100,
                1,
                &budget,
            )
            .unwrap();
        assert_eq!(store.lookup_by_key("tex/grass"), Some(id1));
        assert_eq!(store.get(id1).map(String::as_str), Some("png"));
        assert_eq!(budget.used(), 100);

        let removed = store.remove(id1, &budget).unwrap();
        assert_eq!(removed, "png");
        assert_eq!(budget.used(), 0);
        assert!(store.lookup_by_key("tex/grass").is_none());

        // Reinsert reuses slot 0 with bumped generation 2.
        let id2 = store
            .register(
                Some("tex/grass".into()),
                "texture",
                "webp".into(),
                50,
                2,
                &budget,
            )
            .unwrap();
        assert_eq!(id2.slot(), id1.slot());
        assert_ne!(id2.generation(), id1.generation());

        // Stale id1 is cleanly rejected even though slot 0 is occupied again.
        assert!(store.get(id1).is_none());
        assert!(matches!(
            store.remove(id1, &budget),
            Err(EngineError::InvalidResourceHandle { .. })
        ));
        assert_eq!(store.get(id2).map(String::as_str), Some("webp"));
        assert_eq!(budget.used(), 50);
    }

    #[test]
    fn duplicate_key_and_capacity_checked_before_budget_reservation() {
        let budget = TestBudget::with_limit(100);
        let mut store = ResourceStore::<String>::new(SUB_ASSETS, 1);

        let _id = store
            .register(Some("k1".into()), "mesh", "ok".into(), 60, 0, &budget)
            .unwrap();
        assert_eq!(budget.used(), 60);

        // Capacity error does not reserve bytes.
        assert!(matches!(
            store.register(Some("k2".into()), "mesh", "x".into(), 10, 1, &budget),
            Err(EngineError::ResourceCapacityExceeded { .. })
        ));
        assert_eq!(budget.used(), 60);

        // Duplicate key check also runs before budget reservation.
        let mut bigger = ResourceStore::<String>::new(SUB_ASSETS, 4);
        bigger
            .register(Some("dup".into()), "mesh", "a".into(), 20, 0, &budget)
            .unwrap();
        assert_eq!(budget.used(), 80);
        assert!(matches!(
            bigger.register(Some("dup".into()), "mesh", "b".into(), 20, 1, &budget),
            Err(EngineError::DuplicateResourceKey { .. })
        ));
        assert_eq!(budget.used(), 80);
    }

    #[test]
    fn validation_acquire_release_and_pin_protection() {
        let budget = TestBudget::with_limit(1024);
        let mut store = ResourceStore::<String>::new(SUB_ASSETS, 4);

        let bad_id = store
            .register(Some("bad".into()), "shader", String::new(), 16, 0, &budget)
            .unwrap();
        assert!(matches!(
            store.validate(bad_id, &NonEmptyValidator),
            Err(EngineError::ResourceValidationFailed { .. })
        ));
        assert_eq!(store.meta(bad_id).unwrap().state, ResourceState::Failed);
        assert!(matches!(
            store.acquire(bad_id, 1),
            Err(EngineError::InvalidResourceState { .. })
        ));

        let good_id = store
            .register(Some("good".into()), "shader", "spv".into(), 64, 0, &budget)
            .unwrap();
        // Cannot acquire before validation.
        assert!(matches!(
            store.acquire(good_id, 1),
            Err(EngineError::InvalidResourceState { .. })
        ));

        store.validate(good_id, &NonEmptyValidator).unwrap();
        assert_eq!(store.meta(good_id).unwrap().state, ResourceState::Validated);

        store.acquire(good_id, 5).unwrap();
        store.acquire(good_id, 6).unwrap();
        assert_eq!(store.meta(good_id).unwrap().ref_count, 2);
        assert_eq!(store.meta(good_id).unwrap().state, ResourceState::Active);
        assert_eq!(store.meta(good_id).unwrap().last_access_tick, 6);

        // Cannot remove while pinned.
        assert!(matches!(
            store.remove(good_id, &budget),
            Err(EngineError::ResourceInUse { ref_count: 2, .. })
        ));

        assert_eq!(store.release(good_id).unwrap(), 1);
        assert_eq!(store.release(good_id).unwrap(), 0);
        assert_eq!(store.meta(good_id).unwrap().state, ResourceState::Validated);
        assert!(store.release(good_id).is_err());

        store.remove(good_id, &budget).unwrap();
        assert_eq!(budget.used(), 16);
    }

    #[test]
    fn force_drain_clears_all_entries_and_releases_budget() {
        let budget = TestBudget::with_limit(1024);
        let mut store = ResourceStore::<String>::new(SUB_ASSETS, 8);
        let id1 = store
            .register(Some("a".into()), "audio", "1".into(), 100, 0, &budget)
            .unwrap();
        store.validate(id1, &NonEmptyValidator).unwrap();
        store.acquire(id1, 1).unwrap(); // pinned!
        let _id2 = store
            .register(Some("b".into()), "audio", "2".into(), 200, 0, &budget)
            .unwrap();
        assert_eq!(budget.used(), 300);

        let drained = store.force_drain(&budget);
        assert_eq!(drained, 2);
        assert!(store.is_empty());
        assert_eq!(budget.used(), 0);
        assert!(store.get(id1).is_none());
        assert_eq!(store.stats().total_removals, 2);
    }

    #[test]
    fn budget_denial_leaves_store_clean() {
        let budget = TestBudget::with_limit(50);
        let mut store = ResourceStore::<String>::new(SUB_ASSETS, 4);
        assert!(store
            .register(
                Some("big".into()),
                "texture",
                "huge".into(),
                100,
                0,
                &budget
            )
            .is_err());
        assert!(store.is_empty());
        assert_eq!(budget.used(), 0);
        assert!(store.lookup_by_key("big").is_none());
    }

    #[test]
    fn generation_wrap_skips_zero() {
        assert_eq!(next_generation(1), 2);
        assert_eq!(next_generation(u32::MAX), 1);
    }
}
