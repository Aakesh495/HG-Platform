//! Safe, contiguous sparse-set component storage with zero `unsafe` code.

use std::any::Any;
use std::mem::size_of;

const EMPTY_SLOT: u32 = u32::MAX;

/// Type-erased component column interface stored inside [`crate::world::EntityWorld`].
pub trait AnyComponentStorage: Send + Sync + 'static {
    /// Returns a human-readable component type name for diagnostics.
    fn type_name(&self) -> &'static str;
    /// Downcasts immutably for typed query/component access.
    fn as_any(&self) -> &dyn Any;
    /// Downcasts mutably for typed insertion/removal/mutation.
    fn as_any_mut(&mut self) -> &mut dyn Any;
    /// Removes the component associated with `entity_index`, returning `true` if present.
    fn remove_by_index(&mut self, entity_index: u32) -> bool;
    /// Returns `true` if `entity_index` currently owns a component in this column.
    fn contains_index(&self, entity_index: u32) -> bool;
    /// Returns the number of live components stored.
    fn len(&self) -> usize;
    /// Returns `true` when no components are stored.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Returns the dense storage capacity.
    fn capacity(&self) -> usize;
    /// Returns estimated heap memory usage in bytes (sparse + dense index + dense data).
    fn estimated_bytes(&self) -> u64;
    /// Clears all stored components while keeping or releasing capacity.
    fn clear(&mut self);
}

/// Contiguous sparse-set storage mapping entity slot indices to dense `T` elements.
///
/// Properties:
/// - `O(1)` insert, replace, remove (swap-remove), lookup, and membership check.
/// - Contiguous `dense_data: Vec<T>` gives cache-friendly iteration on APU hardware.
/// - Zero `unsafe` code (bounds-checked indexing only).
#[derive(Debug)]
pub struct SparseSet<T: Send + Sync + 'static> {
    sparse: Vec<u32>,
    dense_entities: Vec<u32>,
    dense_data: Vec<T>,
}

impl<T: Send + Sync + 'static> Default for SparseSet<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Send + Sync + 'static> SparseSet<T> {
    /// Creates an empty sparse set without pre-allocating memory.
    pub fn new() -> Self {
        Self {
            sparse: Vec::new(),
            dense_entities: Vec::new(),
            dense_data: Vec::new(),
        }
    }

    /// Creates a sparse set with pre-allocated dense capacity.
    pub fn with_capacity(dense_capacity: usize) -> Self {
        Self {
            sparse: Vec::new(),
            dense_entities: Vec::with_capacity(dense_capacity),
            dense_data: Vec::with_capacity(dense_capacity),
        }
    }

    /// Inserts or replaces the component for `entity_index`, returning the previous value if any.
    pub fn insert(&mut self, entity_index: u32, value: T) -> Option<T> {
        let idx = entity_index as usize;
        if idx >= self.sparse.len() {
            self.sparse.resize(idx + 1, EMPTY_SLOT);
        }
        let existing = self.sparse[idx];
        if existing != EMPTY_SLOT {
            let slot = existing as usize;
            return Some(std::mem::replace(&mut self.dense_data[slot], value));
        }
        let dense_idx = self.dense_data.len() as u32;
        self.dense_entities.push(entity_index);
        self.dense_data.push(value);
        self.sparse[idx] = dense_idx;
        None
    }

    /// Removes and returns the component for `entity_index` via O(1) swap-remove.
    pub fn remove(&mut self, entity_index: u32) -> Option<T> {
        let idx = entity_index as usize;
        let dense_u32 = *self.sparse.get(idx)?;
        if dense_u32 == EMPTY_SLOT {
            return None;
        }
        let dense_idx = dense_u32 as usize;
        self.sparse[idx] = EMPTY_SLOT;

        let removed = self.dense_data.swap_remove(dense_idx);
        self.dense_entities.swap_remove(dense_idx);
        if let Some(&moved_entity) = self.dense_entities.get(dense_idx) {
            self.sparse[moved_entity as usize] = dense_u32;
        }
        Some(removed)
    }

    /// Returns an immutable reference to `entity_index`'s component, if present.
    #[inline]
    pub fn get(&self, entity_index: u32) -> Option<&T> {
        let dense = *self.sparse.get(entity_index as usize)?;
        if dense == EMPTY_SLOT {
            None
        } else {
            self.dense_data.get(dense as usize)
        }
    }

    /// Returns a mutable reference to `entity_index`'s component, if present.
    #[inline]
    pub fn get_mut(&mut self, entity_index: u32) -> Option<&mut T> {
        let dense = *self.sparse.get(entity_index as usize)?;
        if dense == EMPTY_SLOT {
            None
        } else {
            self.dense_data.get_mut(dense as usize)
        }
    }

    /// Returns `true` if `entity_index` has a component in this sparse set.
    #[inline]
    pub fn contains(&self, entity_index: u32) -> bool {
        self.sparse
            .get(entity_index as usize)
            .is_some_and(|&d| d != EMPTY_SLOT)
    }

    /// Returns the dense slice of entity slot indices aligned with [`Self::dense_data`].
    #[inline]
    pub fn dense_entities(&self) -> &[u32] {
        &self.dense_entities
    }

    /// Returns the contiguous dense slice of components.
    #[inline]
    pub fn dense_data(&self) -> &[T] {
        &self.dense_data
    }

    /// Iterates `(entity_index, &T)` pairs in dense cache-friendly order.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &T)> {
        self.dense_entities
            .iter()
            .copied()
            .zip(self.dense_data.iter())
    }

    /// Iterates `(entity_index, &mut T)` pairs in dense cache-friendly order.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (u32, &mut T)> {
        self.dense_entities
            .iter()
            .copied()
            .zip(self.dense_data.iter_mut())
    }

    /// Shrinks backing sparse and dense allocations to fit current live entries.
    pub fn shrink_to_fit(&mut self) {
        while let Some(&EMPTY_SLOT) = self.sparse.last() {
            self.sparse.pop();
        }
        self.sparse.shrink_to_fit();
        self.dense_entities.shrink_to_fit();
        self.dense_data.shrink_to_fit();
    }
}

impl<T: Send + Sync + 'static> AnyComponentStorage for SparseSet<T> {
    fn type_name(&self) -> &'static str {
        std::any::type_name::<T>()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn remove_by_index(&mut self, entity_index: u32) -> bool {
        self.remove(entity_index).is_some()
    }

    fn contains_index(&self, entity_index: u32) -> bool {
        self.contains(entity_index)
    }

    fn len(&self) -> usize {
        self.dense_data.len()
    }

    fn capacity(&self) -> usize {
        self.dense_data.capacity()
    }

    fn estimated_bytes(&self) -> u64 {
        let sparse_b = self.sparse.capacity() * size_of::<u32>();
        let dense_idx_b = self.dense_entities.capacity() * size_of::<u32>();
        let data_b = self.dense_data.capacity() * size_of::<T>();
        (sparse_b + dense_idx_b + data_b) as u64
    }

    fn clear(&mut self) {
        self.sparse.clear();
        self.dense_entities.clear();
        self.dense_data.clear();
    }
}
