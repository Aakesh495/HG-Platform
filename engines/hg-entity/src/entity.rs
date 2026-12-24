//! Generational entity identity, world scoping, and deterministic lifecycle management.

use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::error::{EntityError, EntityResult};

/// Default hard cap on concurrently allocated entity slots per world.
pub const DEFAULT_MAX_ENTITIES: usize = 1_048_576;

static NEXT_WORLD_ID: AtomicU64 = AtomicU64::new(1);

/// Unique identifier for an HG Entity World instance.
///
/// Prevents handles created in one world from accidentally referencing entities in another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct EntityWorldId(u64);

impl EntityWorldId {
    /// Allocates a process-unique world identifier.
    pub fn next() -> Self {
        Self(NEXT_WORLD_ID.fetch_add(1, Ordering::Relaxed))
    }

    /// Creates an explicit deterministic world identifier (useful in reproducible tests).
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    /// Returns the raw numeric world identifier.
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Generational, world-scoped handle identifying a single entity.
///
/// Uses a non-zero 32-bit generation counter paired with a 32-bit slot index and an
/// [`EntityWorldId`]. Stale handles and cross-world handles are deterministically rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct EntityId {
    world_id: EntityWorldId,
    index: u32,
    generation: NonZeroU32,
}

impl EntityId {
    /// Constructs a handle from explicit parts (primarily for serialization/tests).
    pub const fn from_parts(world_id: EntityWorldId, index: u32, generation: NonZeroU32) -> Self {
        Self {
            world_id,
            index,
            generation,
        }
    }

    /// Returns the owning world identifier.
    pub const fn world_id(self) -> EntityWorldId {
        self.world_id
    }

    /// Returns the compact 32-bit dense slot index within its world.
    pub const fn index(self) -> u32 {
        self.index
    }

    /// Returns the non-zero generation counter distinguishing reused slots.
    pub const fn generation(self) -> NonZeroU32 {
        self.generation
    }

    /// Returns a compact 64-bit `(generation << 32) | index` key scoped within its world.
    pub const fn packed_local_key(self) -> u64 {
        ((self.generation.get() as u64) << 32) | (self.index as u64)
    }
}

/// Explicit lifecycle state of an entity slot inside [`EntityAllocator`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityLifecycleState {
    /// Slot allocated; awaiting activation (`activate_entity`).
    Created,
    /// Entity is live and participates in queries and systems.
    Active,
    /// Marked for deferred destruction at the end of the current tick/flush.
    PendingDestroy,
    /// Entity has been destroyed; slot is retired or queued for recycling.
    Destroyed,
    /// Slot identifier was previously destroyed and is now parked in the free list for reuse.
    Recycled,
}

/// Lifecycle transition event emitted by entity operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityLifecycleEvent {
    /// Entity affected by the transition.
    pub entity: EntityId,
    /// New lifecycle state.
    pub state: EntityLifecycleState,
}

#[derive(Debug, Clone, Copy)]
struct EntitySlot {
    generation: NonZeroU32,
    state: EntityLifecycleState,
    retired: bool,
}

/// Deterministic, bounded allocator managing generational [`EntityId`] slots.
pub struct EntityAllocator {
    world_id: EntityWorldId,
    max_entities: usize,
    slots: Vec<EntitySlot>,
    free_list: VecDeque<u32>,
    pending_destroy: Vec<EntityId>,
    total_created: u64,
    active_count: usize,
    created_count: usize,
    pending_count: usize,
    destroyed_total: u64,
    recycled_total: u64,
    retired_count: usize,
}

impl EntityAllocator {
    /// Creates a new bounded entity allocator for `world_id`.
    pub fn new(world_id: EntityWorldId, max_entities: usize) -> EntityResult<Self> {
        if max_entities == 0 || max_entities > u32::MAX as usize {
            return Err(EntityError::InvalidConfig(format!(
                "max_entities must be within 1..={}, got {max_entities}",
                u32::MAX
            )));
        }
        Ok(Self {
            world_id,
            max_entities,
            slots: Vec::new(),
            free_list: VecDeque::new(),
            pending_destroy: Vec::new(),
            total_created: 0,
            active_count: 0,
            created_count: 0,
            pending_count: 0,
            destroyed_total: 0,
            recycled_total: 0,
            retired_count: 0,
        })
    }

    /// Returns the owning world identifier.
    pub const fn world_id(&self) -> EntityWorldId {
        self.world_id
    }

    /// Allocates a new entity handle in the [`EntityLifecycleState::Created`] state.
    pub fn create(&mut self) -> EntityResult<EntityId> {
        let id = if let Some(idx) = self.free_list.pop_front() {
            let slot = &mut self.slots[idx as usize];
            slot.state = EntityLifecycleState::Created;
            self.recycled_total += 1;
            EntityId::from_parts(self.world_id, idx, slot.generation)
        } else {
            if self.slots.len() >= self.max_entities {
                return Err(EntityError::CapacityExceeded {
                    kind: "entities",
                    limit: self.max_entities,
                });
            }
            let idx = self.slots.len() as u32;
            let gen = NonZeroU32::MIN;
            self.slots.push(EntitySlot {
                generation: gen,
                state: EntityLifecycleState::Created,
                retired: false,
            });
            EntityId::from_parts(self.world_id, idx, gen)
        };
        self.total_created += 1;
        self.created_count += 1;
        Ok(id)
    }

    /// Allocates a new entity handle and immediately transitions it to [`EntityLifecycleState::Active`].
    pub fn spawn_active(&mut self) -> EntityResult<EntityId> {
        let id = self.create()?;
        self.activate(id)?;
        Ok(id)
    }

    /// Transitions an entity from [`EntityLifecycleState::Created`] to [`EntityLifecycleState::Active`].
    pub fn activate(&mut self, id: EntityId) -> EntityResult<()> {
        let slot = self.validate_slot_mut(id)?;
        match slot.state {
            EntityLifecycleState::Created => {
                slot.state = EntityLifecycleState::Active;
                self.created_count -= 1;
                self.active_count += 1;
                Ok(())
            }
            EntityLifecycleState::Active => Ok(()),
            state => Err(EntityError::InvalidLifecycleState { entity: id, state }),
        }
    }

    /// Marks an entity as [`EntityLifecycleState::PendingDestroy`] for deferred flush.
    pub fn mark_pending_destroy(&mut self, id: EntityId) -> EntityResult<bool> {
        let slot = self.validate_slot_mut(id)?;
        match slot.state {
            EntityLifecycleState::Created => {
                slot.state = EntityLifecycleState::PendingDestroy;
                self.created_count -= 1;
                self.pending_count += 1;
                self.pending_destroy.push(id);
                Ok(true)
            }
            EntityLifecycleState::Active => {
                slot.state = EntityLifecycleState::PendingDestroy;
                self.active_count -= 1;
                self.pending_count += 1;
                self.pending_destroy.push(id);
                Ok(true)
            }
            EntityLifecycleState::PendingDestroy => Ok(false),
            EntityLifecycleState::Destroyed | EntityLifecycleState::Recycled => {
                Err(EntityError::StaleEntity(id))
            }
        }
    }

    /// Immediately destroys an entity handle, bumping its generation and queuing slot reuse.
    ///
    /// If a slot reaches `u32::MAX` generation, it is permanently retired rather than wrapping
    /// so stale handles can never alias newly created entities.
    pub fn destroy(&mut self, id: EntityId) -> EntityResult<()> {
        self.check_world(id)?;
        let idx = id.index as usize;
        let Some(slot) = self.slots.get_mut(idx) else {
            return Err(EntityError::StaleEntity(id));
        };
        if slot.retired || slot.generation != id.generation {
            return Err(EntityError::StaleEntity(id));
        }
        match slot.state {
            EntityLifecycleState::Created => self.created_count -= 1,
            EntityLifecycleState::Active => self.active_count -= 1,
            EntityLifecycleState::PendingDestroy => self.pending_count -= 1,
            EntityLifecycleState::Destroyed | EntityLifecycleState::Recycled => {
                return Err(EntityError::StaleEntity(id));
            }
        }
        self.destroyed_total += 1;

        if let Some(next_gen) = slot.generation.checked_add(1) {
            slot.generation = next_gen;
            slot.state = EntityLifecycleState::Recycled;
            self.free_list.push_back(id.index);
        } else {
            slot.state = EntityLifecycleState::Destroyed;
            slot.retired = true;
            self.retired_count += 1;
        }
        Ok(())
    }

    /// Drains all handles marked [`EntityLifecycleState::PendingDestroy`].
    pub fn take_pending_destroys(&mut self) -> Vec<EntityId> {
        std::mem::take(&mut self.pending_destroy)
    }

    /// Returns the lifecycle state of `id`, validating world ownership and generation.
    pub fn state_of(&self, id: EntityId) -> EntityResult<EntityLifecycleState> {
        self.check_world(id)?;
        let Some(slot) = self.slots.get(id.index as usize) else {
            return Err(EntityError::StaleEntity(id));
        };
        if slot.retired || slot.generation != id.generation {
            return Err(EntityError::StaleEntity(id));
        }
        Ok(slot.state)
    }

    /// Returns `true` if `id` refers to a live (`Created`, `Active`, or `PendingDestroy`) entity.
    pub fn is_alive(&self, id: EntityId) -> bool {
        matches!(
            self.state_of(id),
            Ok(EntityLifecycleState::Created
                | EntityLifecycleState::Active
                | EntityLifecycleState::PendingDestroy)
        )
    }

    /// Returns `true` if `id` is currently in [`EntityLifecycleState::Active`].
    pub fn is_active(&self, id: EntityId) -> bool {
        matches!(self.state_of(id), Ok(EntityLifecycleState::Active))
    }

    /// Resolves a live dense slot index back to its current [`EntityId`], if valid.
    pub fn handle_for_index(&self, index: u32) -> Option<EntityId> {
        let slot = self.slots.get(index as usize)?;
        if slot.retired
            || matches!(
                slot.state,
                EntityLifecycleState::Destroyed | EntityLifecycleState::Recycled
            )
        {
            return None;
        }
        Some(EntityId::from_parts(self.world_id, index, slot.generation))
    }

    /// Total entities ever allocated (including recycled allocations).
    pub const fn total_created(&self) -> u64 {
        self.total_created
    }

    /// Entities currently in [`EntityLifecycleState::Active`].
    pub const fn active_count(&self) -> usize {
        self.active_count
    }

    /// Entities currently in [`EntityLifecycleState::Created`].
    pub const fn created_count(&self) -> usize {
        self.created_count
    }

    /// Entities currently in [`EntityLifecycleState::PendingDestroy`].
    pub const fn pending_destroy_count(&self) -> usize {
        self.pending_count
    }

    /// Total entities destroyed across the allocator's lifetime.
    pub const fn destroyed_total(&self) -> u64 {
        self.destroyed_total
    }

    /// Total times a destroyed slot identifier was recycled.
    pub const fn recycled_total(&self) -> u64 {
        self.recycled_total
    }

    /// Permanently retired slots whose generation reached `u32::MAX`.
    pub const fn retired_count(&self) -> usize {
        self.retired_count
    }

    /// Number of allocated slots in the backing vector (high-water mark).
    pub fn slot_capacity(&self) -> usize {
        self.slots.len()
    }

    /// Estimated heap bytes held by the allocator metadata.
    pub fn estimated_bytes(&self) -> u64 {
        let slots_bytes = self.slots.capacity() * std::mem::size_of::<EntitySlot>();
        let free_bytes = self.free_list.capacity() * std::mem::size_of::<u32>();
        let pend_bytes = self.pending_destroy.capacity() * std::mem::size_of::<EntityId>();
        (slots_bytes + free_bytes + pend_bytes) as u64
    }

    /// Destroys all tracking state when a world shuts down.
    pub fn clear(&mut self) {
        self.slots.clear();
        self.free_list.clear();
        self.pending_destroy.clear();
        self.active_count = 0;
        self.created_count = 0;
        self.pending_count = 0;
    }

    fn check_world(&self, id: EntityId) -> EntityResult<()> {
        if id.world_id != self.world_id {
            return Err(EntityError::WorldMismatch {
                entity: id,
                expected: id.world_id,
                actual: self.world_id,
            });
        }
        Ok(())
    }

    fn validate_slot_mut(&mut self, id: EntityId) -> EntityResult<&mut EntitySlot> {
        self.check_world(id)?;
        let Some(slot) = self.slots.get_mut(id.index as usize) else {
            return Err(EntityError::StaleEntity(id));
        };
        if slot.retired || slot.generation != id.generation {
            return Err(EntityError::StaleEntity(id));
        }
        Ok(slot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_retires_permanently_at_max_generation_without_wrapping() {
        let mut alloc = EntityAllocator::new(EntityWorldId::from_raw(99), 4).unwrap();
        let id = alloc.spawn_active().unwrap();
        alloc.slots[id.index() as usize].generation = NonZeroU32::MAX;
        let max_gen_handle = EntityId::from_parts(alloc.world_id(), id.index(), NonZeroU32::MAX);

        assert_eq!(
            alloc.state_of(max_gen_handle),
            Ok(EntityLifecycleState::Active)
        );
        alloc.destroy(max_gen_handle).unwrap();

        assert_eq!(alloc.retired_count(), 1);
        assert_eq!(alloc.destroyed_total(), 1);
        assert_eq!(alloc.recycled_total(), 0);
        assert_eq!(alloc.free_list.len(), 0);
        assert_eq!(
            alloc.state_of(max_gen_handle),
            Err(EntityError::StaleEntity(max_gen_handle))
        );
        // Next spawn allocates slot 1 instead of wrapping slot 0 back to generation 1.
        let next = alloc.spawn_active().unwrap();
        assert_eq!(next.index(), 1);
        assert_eq!(next.generation(), NonZeroU32::MIN);
    }
}
