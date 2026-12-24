//! Safe, deterministic entity world with sparse-set component storage and indexed queries.

use std::any::TypeId;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;
use std::time::Instant;

use crate::diagnostics::EntityDiagnosticsSnapshot;
use crate::entity::{
    EntityAllocator, EntityId, EntityLifecycleState, EntityWorldId, DEFAULT_MAX_ENTITIES,
};
use crate::error::{EntityError, EntityResult};
use crate::storage::{AnyComponentStorage, SparseSet};

/// Primary container owning generational entities and sparse-set component columns.
///
/// Safety model:
/// - Zero `unsafe` code (`#![forbid(unsafe_code)]`).
/// - Each component column is guarded by a `RwLock`, so simultaneous disjoint component borrows
///   (`for_each_two_mut::<A, B>`) succeed without aliasing, while conflicting borrows
///   (`A == B` mutable or nested access) fail deterministically with
///   [`EntityError::ComponentBorrowConflict`] instead of panicking or causing UB.
/// - Queries iterate the **smallest** dense set involved and probe the remaining columns in `O(1)`.
pub struct EntityWorld {
    allocator: EntityAllocator,
    active: bool,
    storages: HashMap<TypeId, RwLock<Box<dyn AnyComponentStorage>>>,
    query_count: AtomicU64,
    last_query_us: AtomicU64,
}

impl EntityWorld {
    /// Creates a new active world with a process-unique [`EntityWorldId`] and default entity cap.
    pub fn new() -> Self {
        Self::with_capacity(EntityWorldId::next(), DEFAULT_MAX_ENTITIES)
            .expect("default max entities is valid")
    }

    /// Creates a new active world with explicit `world_id` and bounded `max_entities`.
    pub fn with_capacity(world_id: EntityWorldId, max_entities: usize) -> EntityResult<Self> {
        Ok(Self {
            allocator: EntityAllocator::new(world_id, max_entities)?,
            active: true,
            storages: HashMap::new(),
            query_count: AtomicU64::new(0),
            last_query_us: AtomicU64::new(0),
        })
    }

    /// Returns this world's unique identifier.
    pub const fn world_id(&self) -> EntityWorldId {
        self.allocator.world_id()
    }

    /// Returns `true` if the world is currently open for entity and component operations.
    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// Shuts down the world, clearing all entities and components and rejecting future mutations.
    pub fn close(&mut self) {
        for lock in self.storages.values_mut() {
            if let Ok(storage) = lock.get_mut() {
                storage.clear();
            }
        }
        self.allocator.clear();
        self.active = false;
    }

    fn ensure_open(&self) -> EntityResult<()> {
        if !self.active {
            return Err(EntityError::WorldClosed(self.world_id()));
        }
        Ok(())
    }

    /// Registers a component type `T` with empty sparse-set storage.
    pub fn register_component<T: Send + Sync + 'static>(&mut self) -> EntityResult<()> {
        self.ensure_open()?;
        let tid = TypeId::of::<T>();
        if self.storages.contains_key(&tid) {
            return Err(EntityError::ComponentAlreadyRegistered(
                std::any::type_name::<T>(),
            ));
        }
        self.storages
            .insert(tid, RwLock::new(Box::new(SparseSet::<T>::new())));
        Ok(())
    }

    /// Returns `true` if component type `T` is registered in this world.
    pub fn is_component_registered<T: Send + Sync + 'static>(&self) -> bool {
        self.storages.contains_key(&TypeId::of::<T>())
    }

    /// Allocates an entity handle in the [`EntityLifecycleState::Created`] state.
    pub fn create_entity(&mut self) -> EntityResult<EntityId> {
        self.ensure_open()?;
        self.allocator.create()
    }

    /// Allocates an entity handle directly in the [`EntityLifecycleState::Active`] state.
    pub fn spawn(&mut self) -> EntityResult<EntityId> {
        self.ensure_open()?;
        self.allocator.spawn_active()
    }

    /// Transitions a [`EntityLifecycleState::Created`] entity to [`EntityLifecycleState::Active`].
    pub fn activate_entity(&mut self, id: EntityId) -> EntityResult<()> {
        self.ensure_open()?;
        self.allocator.activate(id)
    }

    /// Returns the validated lifecycle state of `id`.
    pub fn entity_state(&self, id: EntityId) -> EntityResult<EntityLifecycleState> {
        self.allocator.state_of(id)
    }

    /// Returns `true` if `id` is live in this world.
    pub fn is_alive(&self, id: EntityId) -> bool {
        self.allocator.is_alive(id)
    }

    /// Marks `id` for deferred destruction at the next [`Self::flush_pending_destroys`] call.
    pub fn mark_pending_destroy(&mut self, id: EntityId) -> EntityResult<bool> {
        self.ensure_open()?;
        self.allocator.mark_pending_destroy(id)
    }

    /// Immediately destroys `id`, removing all attached components and bumping its generation.
    pub fn destroy_entity(&mut self, id: EntityId) -> EntityResult<()> {
        self.ensure_open()?;
        self.allocator.destroy(id)?;
        for lock in self.storages.values_mut() {
            if let Ok(storage) = lock.get_mut() {
                storage.remove_by_index(id.index());
            }
        }
        Ok(())
    }

    /// Destroys all entities previously queued via [`Self::mark_pending_destroy`].
    pub fn flush_pending_destroys(&mut self) -> EntityResult<usize> {
        self.ensure_open()?;
        let pending = self.allocator.take_pending_destroys();
        let mut flushed = 0usize;
        for id in pending {
            if self.destroy_entity(id).is_ok() {
                flushed += 1;
            }
        }
        Ok(flushed)
    }

    /// Attaches or replaces component `T` on a live entity, returning any previous value.
    pub fn insert<T: Send + Sync + 'static>(
        &mut self,
        id: EntityId,
        value: T,
    ) -> EntityResult<Option<T>> {
        self.ensure_open()?;
        let state = self.allocator.state_of(id)?;
        if matches!(
            state,
            EntityLifecycleState::Destroyed | EntityLifecycleState::Recycled
        ) {
            return Err(EntityError::StaleEntity(id));
        }
        let lock = self
            .storages
            .get_mut(&TypeId::of::<T>())
            .ok_or_else(EntityError::unregistered::<T>)?;
        let storage = lock
            .get_mut()
            .map_err(|_| EntityError::borrow_conflict::<T>())?;
        let set = storage
            .as_any_mut()
            .downcast_mut::<SparseSet<T>>()
            .ok_or_else(EntityError::unregistered::<T>)?;
        Ok(set.insert(id.index(), value))
    }

    /// Replaces component `T` on `id` if already present, returning the previous value.
    pub fn replace<T: Send + Sync + 'static>(
        &mut self,
        id: EntityId,
        value: T,
    ) -> EntityResult<Option<T>> {
        self.ensure_open()?;
        let _ = self.allocator.state_of(id)?;
        let lock = self
            .storages
            .get_mut(&TypeId::of::<T>())
            .ok_or_else(EntityError::unregistered::<T>)?;
        let storage = lock
            .get_mut()
            .map_err(|_| EntityError::borrow_conflict::<T>())?;
        let set = storage
            .as_any_mut()
            .downcast_mut::<SparseSet<T>>()
            .ok_or_else(EntityError::unregistered::<T>)?;
        if !set.contains(id.index()) {
            return Ok(None);
        }
        Ok(set.insert(id.index(), value))
    }

    /// Removes and returns component `T` from `id`, if present.
    pub fn remove<T: Send + Sync + 'static>(&mut self, id: EntityId) -> EntityResult<Option<T>> {
        self.ensure_open()?;
        let _ = self.allocator.state_of(id)?;
        let lock = self
            .storages
            .get_mut(&TypeId::of::<T>())
            .ok_or_else(EntityError::unregistered::<T>)?;
        let storage = lock
            .get_mut()
            .map_err(|_| EntityError::borrow_conflict::<T>())?;
        let set = storage
            .as_any_mut()
            .downcast_mut::<SparseSet<T>>()
            .ok_or_else(EntityError::unregistered::<T>)?;
        Ok(set.remove(id.index()))
    }

    /// Returns `true` if live entity `id` currently owns component `T`.
    pub fn has<T: Send + Sync + 'static>(&self, id: EntityId) -> EntityResult<bool> {
        self.ensure_open()?;
        let _ = self.allocator.state_of(id)?;
        let lock = self
            .storages
            .get(&TypeId::of::<T>())
            .ok_or_else(EntityError::unregistered::<T>)?;
        let guard = lock
            .try_read()
            .map_err(|_| EntityError::borrow_conflict::<T>())?;
        Ok(guard.contains_index(id.index()))
    }

    /// Passes an immutable reference to `id`'s component `T` into `f`, validating handle liveness.
    pub fn with_component<T: Send + Sync + 'static, R>(
        &self,
        id: EntityId,
        f: impl FnOnce(Option<&T>) -> R,
    ) -> EntityResult<R> {
        self.ensure_open()?;
        let _ = self.allocator.state_of(id)?;
        let lock = self
            .storages
            .get(&TypeId::of::<T>())
            .ok_or_else(EntityError::unregistered::<T>)?;
        let guard = lock
            .try_read()
            .map_err(|_| EntityError::borrow_conflict::<T>())?;
        let set = guard
            .as_any()
            .downcast_ref::<SparseSet<T>>()
            .ok_or_else(EntityError::unregistered::<T>)?;
        Ok(f(set.get(id.index())))
    }

    /// Passes a mutable reference to `id`'s component `T` into `f`, validating handle liveness.
    pub fn with_component_mut<T: Send + Sync + 'static, R>(
        &self,
        id: EntityId,
        f: impl FnOnce(Option<&mut T>) -> R,
    ) -> EntityResult<R> {
        self.ensure_open()?;
        let _ = self.allocator.state_of(id)?;
        let lock = self
            .storages
            .get(&TypeId::of::<T>())
            .ok_or_else(EntityError::unregistered::<T>)?;
        let mut guard = lock
            .try_write()
            .map_err(|_| EntityError::borrow_conflict::<T>())?;
        let set = guard
            .as_any_mut()
            .downcast_mut::<SparseSet<T>>()
            .ok_or_else(EntityError::unregistered::<T>)?;
        Ok(f(set.get_mut(id.index())))
    }

    /// Returns a cloned copy of component `T` on `id` if present.
    pub fn get_cloned<T: Clone + Send + Sync + 'static>(
        &self,
        id: EntityId,
    ) -> EntityResult<Option<T>> {
        self.with_component::<T, _>(id, |opt| opt.cloned())
    }

    /// Iterates every active entity owning component `A` (zero heap allocations).
    pub fn for_each_one<A: Send + Sync + 'static>(
        &self,
        mut f: impl FnMut(EntityId, &A),
    ) -> EntityResult<usize> {
        self.ensure_open()?;
        let start = Instant::now();
        let lock_a = self
            .storages
            .get(&TypeId::of::<A>())
            .ok_or_else(EntityError::unregistered::<A>)?;
        let guard_a = lock_a
            .try_read()
            .map_err(|_| EntityError::borrow_conflict::<A>())?;
        let set_a = guard_a
            .as_any()
            .downcast_ref::<SparseSet<A>>()
            .ok_or_else(EntityError::unregistered::<A>)?;

        let mut visited = 0usize;
        for (idx, a) in set_a.iter() {
            if let Some(id) = self.allocator.handle_for_index(idx) {
                if self.allocator.is_active(id) {
                    f(id, a);
                    visited += 1;
                }
            }
        }
        self.record_query(start);
        Ok(visited)
    }

    /// Iterates every active entity owning component `A` with mutable access to `A`.
    pub fn for_each_one_mut<A: Send + Sync + 'static>(
        &self,
        mut f: impl FnMut(EntityId, &mut A),
    ) -> EntityResult<usize> {
        self.ensure_open()?;
        let start = Instant::now();
        let lock_a = self
            .storages
            .get(&TypeId::of::<A>())
            .ok_or_else(EntityError::unregistered::<A>)?;
        let mut guard_a = lock_a
            .try_write()
            .map_err(|_| EntityError::borrow_conflict::<A>())?;
        let set_a = guard_a
            .as_any_mut()
            .downcast_mut::<SparseSet<A>>()
            .ok_or_else(EntityError::unregistered::<A>)?;

        let mut visited = 0usize;
        for (idx, a) in set_a.iter_mut() {
            if let Some(id) = self.allocator.handle_for_index(idx) {
                if self.allocator.is_active(id) {
                    f(id, a);
                    visited += 1;
                }
            }
        }
        self.record_query(start);
        Ok(visited)
    }

    /// Iterates every active entity owning both `A` and `B` (indexed via the smaller dense set).
    pub fn for_each_two<A: Send + Sync + 'static, B: Send + Sync + 'static>(
        &self,
        mut f: impl FnMut(EntityId, &A, &B),
    ) -> EntityResult<usize> {
        self.ensure_open()?;
        let start = Instant::now();
        let lock_a = self
            .storages
            .get(&TypeId::of::<A>())
            .ok_or_else(EntityError::unregistered::<A>)?;
        let lock_b = self
            .storages
            .get(&TypeId::of::<B>())
            .ok_or_else(EntityError::unregistered::<B>)?;
        let guard_a = lock_a
            .try_read()
            .map_err(|_| EntityError::borrow_conflict::<A>())?;
        let guard_b = lock_b
            .try_read()
            .map_err(|_| EntityError::borrow_conflict::<B>())?;
        let set_a = guard_a
            .as_any()
            .downcast_ref::<SparseSet<A>>()
            .ok_or_else(EntityError::unregistered::<A>)?;
        let set_b = guard_b
            .as_any()
            .downcast_ref::<SparseSet<B>>()
            .ok_or_else(EntityError::unregistered::<B>)?;

        let mut visited = 0usize;
        if set_a.len() <= set_b.len() {
            for (idx, a) in set_a.iter() {
                if let Some(b) = set_b.get(idx) {
                    if let Some(id) = self.allocator.handle_for_index(idx) {
                        if self.allocator.is_active(id) {
                            f(id, a, b);
                            visited += 1;
                        }
                    }
                }
            }
        } else {
            for (idx, b) in set_b.iter() {
                if let Some(a) = set_a.get(idx) {
                    if let Some(id) = self.allocator.handle_for_index(idx) {
                        if self.allocator.is_active(id) {
                            f(id, a, b);
                            visited += 1;
                        }
                    }
                }
            }
        }
        self.record_query(start);
        Ok(visited)
    }

    /// Iterates every active entity owning both `A` and `B` with mutable access to both.
    /// Rejects `A == B` deterministically with [`EntityError::ComponentBorrowConflict`].
    pub fn for_each_two_mut<A: Send + Sync + 'static, B: Send + Sync + 'static>(
        &self,
        mut f: impl FnMut(EntityId, &mut A, &mut B),
    ) -> EntityResult<usize> {
        self.ensure_open()?;
        if TypeId::of::<A>() == TypeId::of::<B>() {
            return Err(EntityError::borrow_conflict::<A>());
        }
        let start = Instant::now();
        let lock_a = self
            .storages
            .get(&TypeId::of::<A>())
            .ok_or_else(EntityError::unregistered::<A>)?;
        let lock_b = self
            .storages
            .get(&TypeId::of::<B>())
            .ok_or_else(EntityError::unregistered::<B>)?;
        let mut guard_a = lock_a
            .try_write()
            .map_err(|_| EntityError::borrow_conflict::<A>())?;
        let mut guard_b = lock_b
            .try_write()
            .map_err(|_| EntityError::borrow_conflict::<B>())?;
        let set_a = guard_a
            .as_any_mut()
            .downcast_mut::<SparseSet<A>>()
            .ok_or_else(EntityError::unregistered::<A>)?;
        let set_b = guard_b
            .as_any_mut()
            .downcast_mut::<SparseSet<B>>()
            .ok_or_else(EntityError::unregistered::<B>)?;

        let mut visited = 0usize;
        if set_a.len() <= set_b.len() {
            for (idx, a) in set_a.iter_mut() {
                if let Some(b) = set_b.get_mut(idx) {
                    if let Some(id) = self.allocator.handle_for_index(idx) {
                        if self.allocator.is_active(id) {
                            f(id, a, b);
                            visited += 1;
                        }
                    }
                }
            }
        } else {
            for (idx, b) in set_b.iter_mut() {
                if let Some(a) = set_a.get_mut(idx) {
                    if let Some(id) = self.allocator.handle_for_index(idx) {
                        if self.allocator.is_active(id) {
                            f(id, a, b);
                            visited += 1;
                        }
                    }
                }
            }
        }
        self.record_query(start);
        Ok(visited)
    }

    /// Iterates every active entity owning `A` and `B`, **excluding** entities with `C`.
    pub fn for_each_two_without<
        A: Send + Sync + 'static,
        B: Send + Sync + 'static,
        C: Send + Sync + 'static,
    >(
        &self,
        mut f: impl FnMut(EntityId, &A, &B),
    ) -> EntityResult<usize> {
        self.ensure_open()?;
        let start = Instant::now();
        let lock_a = self
            .storages
            .get(&TypeId::of::<A>())
            .ok_or_else(EntityError::unregistered::<A>)?;
        let lock_b = self
            .storages
            .get(&TypeId::of::<B>())
            .ok_or_else(EntityError::unregistered::<B>)?;
        let lock_c = self.storages.get(&TypeId::of::<C>());

        let guard_a = lock_a
            .try_read()
            .map_err(|_| EntityError::borrow_conflict::<A>())?;
        let guard_b = lock_b
            .try_read()
            .map_err(|_| EntityError::borrow_conflict::<B>())?;
        let guard_c = match lock_c {
            Some(l) => Some(
                l.try_read()
                    .map_err(|_| EntityError::borrow_conflict::<C>())?,
            ),
            None => None,
        };

        let set_a = guard_a
            .as_any()
            .downcast_ref::<SparseSet<A>>()
            .ok_or_else(EntityError::unregistered::<A>)?;
        let set_b = guard_b
            .as_any()
            .downcast_ref::<SparseSet<B>>()
            .ok_or_else(EntityError::unregistered::<B>)?;

        let mut visited = 0usize;
        if set_a.len() <= set_b.len() {
            for (idx, a) in set_a.iter() {
                if guard_c.as_ref().is_some_and(|c| c.contains_index(idx)) {
                    continue;
                }
                if let Some(b) = set_b.get(idx) {
                    if let Some(id) = self.allocator.handle_for_index(idx) {
                        if self.allocator.is_active(id) {
                            f(id, a, b);
                            visited += 1;
                        }
                    }
                }
            }
        } else {
            for (idx, b) in set_b.iter() {
                if guard_c.as_ref().is_some_and(|c| c.contains_index(idx)) {
                    continue;
                }
                if let Some(a) = set_a.get(idx) {
                    if let Some(id) = self.allocator.handle_for_index(idx) {
                        if self.allocator.is_active(id) {
                            f(id, a, b);
                            visited += 1;
                        }
                    }
                }
            }
        }
        self.record_query(start);
        Ok(visited)
    }

    /// Collects all active entity handles owning component `A` (safe for structural mutation afterward).
    pub fn collect_entities_with<A: Send + Sync + 'static>(&self) -> EntityResult<Vec<EntityId>> {
        let mut out = Vec::new();
        self.for_each_one::<A>(|id, _| out.push(id))?;
        Ok(out)
    }

    /// Returns a structured diagnostics snapshot for observability and telemetry.
    pub fn diagnostics_snapshot(
        &self,
        system_count: usize,
        last_tick_us: u64,
        system_timings: Vec<crate::diagnostics::EntitySystemTimingSnapshot>,
    ) -> EntityDiagnosticsSnapshot {
        let mut component_counts = BTreeMap::new();
        let mut storage_capacity = 0usize;
        let mut estimated_storage_bytes = self.allocator.estimated_bytes();

        for lock in self.storages.values() {
            if let Ok(guard) = lock.try_read() {
                component_counts.insert(guard.type_name().to_owned(), guard.len());
                storage_capacity = storage_capacity.saturating_add(guard.capacity());
                estimated_storage_bytes =
                    estimated_storage_bytes.saturating_add(guard.estimated_bytes());
            }
        }

        EntityDiagnosticsSnapshot {
            world_id: self.world_id(),
            world_active: self.active,
            total_created: self.allocator.total_created(),
            active_entities: self.allocator.active_count(),
            created_entities: self.allocator.created_count(),
            pending_destroy_entities: self.allocator.pending_destroy_count(),
            destroyed_entities: self.allocator.destroyed_total(),
            recycled_ids: self.allocator.recycled_total(),
            retired_slots: self.allocator.retired_count(),
            registered_components: self.storages.len(),
            component_counts,
            storage_capacity,
            estimated_storage_bytes,
            query_count: self.query_count.load(Ordering::Relaxed),
            last_query_us: self.last_query_us.load(Ordering::Relaxed),
            system_count,
            last_tick_us,
            system_timings,
        }
    }

    /// Returns total estimated heap bytes currently held by allocator + all component columns.
    pub fn estimated_bytes(&self) -> u64 {
        let mut total = self.allocator.estimated_bytes();
        for lock in self.storages.values() {
            if let Ok(guard) = lock.try_read() {
                total = total.saturating_add(guard.estimated_bytes());
            }
        }
        total
    }

    fn record_query(&self, start: Instant) {
        self.query_count.fetch_add(1, Ordering::Relaxed);
        let us = start.elapsed().as_micros() as u64;
        self.last_query_us.store(us, Ordering::Relaxed);
    }
}

impl Default for EntityWorld {
    fn default() -> Self {
        Self::new()
    }
}
