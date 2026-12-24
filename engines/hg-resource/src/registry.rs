//! Central type-safe resource registry coordinating identity, loaders, cache, and lifetimes.

use std::any::TypeId;
use std::collections::{HashMap, VecDeque};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Instant;

use crate::cache::{CacheStats, ResourceCachePolicy};
use crate::diagnostics::ResourceDiagnosticsSnapshot;
use crate::error::{ResourceError, ResourceResult};
use crate::graph::ResourceDependencyGraph;
use crate::identity::{normalize_logical_path, AssetHandle, AssetId, AssetLoadState, ResourceKind};
use crate::pipeline::{extension_of, DecodedPayload, ResourceImporter};
use crate::security::ConfinedAssetRoot;

struct ResourceSlot {
    asset_id: AssetId,
    logical_path: String,
    kind: ResourceKind,
    generation: NonZeroU32,
    version: u64,
    retired: bool,
    state: AssetLoadState,
    ref_count: usize,
    payload: Option<DecodedPayload>,
    type_id: Option<TypeId>,
    last_error: Option<String>,
}

/// Centralized HG Resource Registry managing identity, typed handles, pinning, LRU cache,
/// dependency validation, importers, and atomic reload replacement.
pub struct ResourceRegistry {
    root: Option<ConfinedAssetRoot>,
    slots: Vec<ResourceSlot>,
    free_list: VecDeque<u32>,
    by_id: HashMap<AssetId, u32>,
    importers: Vec<Arc<dyn ResourceImporter>>,
    cache: ResourceCachePolicy,
    graph: ResourceDependencyGraph,
    total_loads: u64,
    failed_loads: u64,
    reload_count: u64,
    last_load_us: u64,
    last_decode_us: u64,
    active: bool,
}

impl ResourceRegistry {
    /// Creates a new registry enforcing `cache_budget_bytes` (optional confined disk root).
    pub fn new(root: Option<ConfinedAssetRoot>, cache_budget_bytes: u64) -> ResourceResult<Self> {
        Ok(Self {
            root,
            slots: Vec::new(),
            free_list: VecDeque::new(),
            by_id: HashMap::new(),
            importers: Vec::new(),
            cache: ResourceCachePolicy::new(cache_budget_bytes)?,
            graph: ResourceDependencyGraph::new(),
            total_loads: 0,
            failed_loads: 0,
            reload_count: 0,
            last_load_us: 0,
            last_decode_us: 0,
            active: true,
        })
    }

    fn ensure_active(&self) -> ResourceResult<()> {
        if !self.active {
            return Err(ResourceError::ShutDown);
        }
        Ok(())
    }

    /// Registers a modular [`ResourceImporter`].
    pub fn register_importer(&mut self, importer: Arc<dyn ResourceImporter>) {
        self.importers.push(importer);
    }

    /// Returns a matching importer for `(kind, extension)`, if registered.
    pub fn find_importer(
        &self,
        kind: ResourceKind,
        extension: &str,
    ) -> Option<Arc<dyn ResourceImporter>> {
        let ext = extension.to_ascii_lowercase();
        // Prefer exact extension match first, then wildcard importer for the kind.
        self.importers
            .iter()
            .find(|imp| imp.kind() == kind && imp.extensions().contains(&ext.as_str()))
            .or_else(|| {
                self.importers
                    .iter()
                    .find(|imp| imp.kind() == kind && imp.extensions().is_empty())
            })
            .cloned()
    }

    /// Registers metadata for a logical asset path without loading payload bytes yet.
    pub fn register_asset(
        &mut self,
        logical_path: &str,
        kind: ResourceKind,
    ) -> ResourceResult<AssetId> {
        self.ensure_active()?;
        let normalized = normalize_logical_path(logical_path)?;
        let id = AssetId::from_logical_key(&normalized)?;
        if self.by_id.contains_key(&id) {
            return Err(ResourceError::AlreadyRegistered(id));
        }
        let slot_idx = if let Some(idx) = self.free_list.pop_front() {
            let slot = &mut self.slots[idx as usize];
            slot.asset_id = id;
            slot.logical_path = normalized;
            slot.kind = kind;
            slot.version = 0;
            slot.state = AssetLoadState::Unloaded;
            slot.ref_count = 0;
            slot.payload = None;
            slot.type_id = None;
            slot.last_error = None;
            idx
        } else {
            let idx = self.slots.len() as u32;
            self.slots.push(ResourceSlot {
                asset_id: id,
                logical_path: normalized,
                kind,
                generation: NonZeroU32::MIN,
                version: 0,
                retired: false,
                state: AssetLoadState::Unloaded,
                ref_count: 0,
                payload: None,
                type_id: None,
                last_error: None,
            });
            idx
        };
        self.by_id.insert(id, slot_idx);
        Ok(id)
    }

    /// Registers an asset if absent and returns its [`AssetId`].
    pub fn get_or_register(
        &mut self,
        logical_path: &str,
        kind: ResourceKind,
    ) -> ResourceResult<AssetId> {
        let normalized = normalize_logical_path(logical_path)?;
        let id = AssetId::from_logical_key(&normalized)?;
        if self.by_id.contains_key(&id) {
            return Ok(id);
        }
        self.register_asset(&normalized, kind)
    }

    /// Loads an asset synchronously from the confined asset root, decodes via registered importer,
    /// enforces the CPU memory budget (evicting unpinned LRU entries), and returns a typed handle.
    pub fn load<T: Send + Sync + 'static>(
        &mut self,
        id: AssetId,
    ) -> ResourceResult<AssetHandle<T>> {
        self.ensure_active()?;
        let root = self
            .root
            .as_ref()
            .ok_or_else(|| {
                ResourceError::InvalidConfig("no confined asset root configured".to_owned())
            })?
            .clone();
        let (path, kind) = {
            let slot = self.slot(id)?;
            (slot.logical_path.clone(), slot.kind)
        };
        let load_start = Instant::now();
        let raw = match root.read_bounded(&path) {
            Ok(b) => b,
            Err(e) => {
                self.failed_loads += 1;
                if let Ok(s) = self.slot_mut(id) {
                    s.state = AssetLoadState::Failed;
                    s.last_error = Some(e.to_string());
                }
                return Err(e);
            }
        };
        let load_us = load_start.elapsed().as_micros() as u64;
        self.last_load_us = load_us;
        self.load_from_bytes::<T>(id, &raw, kind, &path)
    }

    /// Decodes and commits pre-loaded raw bytes into the registry atomically (used by async runtime & hot reload).
    pub fn commit_decoded<T: Send + Sync + 'static>(
        &mut self,
        id: AssetId,
        payload: DecodedPayload,
        is_reload: bool,
    ) -> ResourceResult<AssetHandle<T>> {
        self.ensure_active()?;
        let expected_tid = TypeId::of::<T>();
        if !payload.data.is::<T>() {
            return Err(ResourceError::TypeMismatch {
                asset_id: id,
                expected: std::any::type_name::<T>(),
                actual: payload.type_name,
            });
        }
        // Plan evictions BEFORE mutating the slot so budget failure preserves any previous live payload!
        let victims = self.cache.plan_evictions(payload.cpu_bytes, Some(id))?;
        for victim in victims {
            self.evict_slot(victim);
        }

        let pinned = self.slot(id)?.ref_count > 0;
        let bytes = payload.cpu_bytes;
        let (slot_idx, gen, ver) = {
            let slot_idx = *self.by_id.get(&id).ok_or(ResourceError::NotFound(id))?;
            let slot = &mut self.slots[slot_idx as usize];
            slot.version = slot.version.saturating_add(1);
            slot.payload = Some(payload);
            slot.type_id = Some(expected_tid);
            slot.state = AssetLoadState::Loaded;
            slot.last_error = None;
            (slot_idx, slot.generation, slot.version)
        };
        self.cache.insert(id, bytes, pinned);
        self.total_loads += 1;
        if is_reload {
            self.reload_count += 1;
        }
        let _ = expected_tid;
        Ok(AssetHandle::from_parts(id, slot_idx, gen, ver))
    }

    /// Inserts an already-constructed typed resource directly in memory (e.g., procedural or test asset).
    pub fn insert_memory<T: Send + Sync + 'static>(
        &mut self,
        logical_path: &str,
        kind: ResourceKind,
        value: T,
        cpu_bytes: u64,
        content_hash: String,
    ) -> ResourceResult<AssetHandle<T>> {
        let id = self.get_or_register(logical_path, kind)?;
        let payload = DecodedPayload {
            data: Box::new(value),
            type_name: std::any::type_name::<T>(),
            cpu_bytes,
            content_hash,
            format_version: 1,
        };
        self.commit_decoded::<T>(id, payload, false)
    }

    /// Decodes raw bytes with the matching registered importer and commits atomically.
    pub fn load_from_bytes<T: Send + Sync + 'static>(
        &mut self,
        id: AssetId,
        raw: &[u8],
        kind: ResourceKind,
        logical_path: &str,
    ) -> ResourceResult<AssetHandle<T>> {
        let ext = extension_of(logical_path);
        let importer = self
            .find_importer(kind, &ext)
            .ok_or(ResourceError::UnsupportedFormat {
                kind,
                extension: ext,
            })?;
        let dec_start = Instant::now();
        let payload = match importer.import(id, raw) {
            Ok(p) => p,
            Err(e) => {
                self.failed_loads += 1;
                if let Ok(s) = self.slot_mut(id) {
                    // Preserve last known good resource if one was already loaded!
                    if s.payload.is_none() {
                        s.state = AssetLoadState::Failed;
                    }
                    s.last_error = Some(e.to_string());
                }
                return Err(e);
            }
        };
        self.last_decode_us = dec_start.elapsed().as_micros() as u64;
        let is_reload = self.slot(id)?.payload.is_some();
        self.commit_decoded::<T>(id, payload, is_reload)
    }

    /// Reloads an existing asset from disk atomically; on error, retains the previous live resource.
    pub fn reload<T: Send + Sync + 'static>(
        &mut self,
        id: AssetId,
    ) -> ResourceResult<(AssetHandle<T>, Vec<AssetId>)> {
        let handle = self.load::<T>(id)?;
        let affected = self.graph.reload_propagation_order(id)?;
        Ok((handle, affected))
    }

    /// Looks up a typed resource immutably via [`AssetHandle<T>`], validating slot/generation/type
    /// and updating LRU cache recency.
    pub fn get<T: Send + Sync + 'static>(&mut self, handle: AssetHandle<T>) -> ResourceResult<&T> {
        self.ensure_active()?;
        let slot = self
            .slots
            .get(handle.slot() as usize)
            .ok_or(ResourceError::StaleHandle {
                reason: "slot out of bounds",
            })?;
        if slot.retired
            || slot.generation != handle.generation()
            || slot.asset_id != handle.asset_id()
        {
            return Err(ResourceError::StaleHandle {
                reason: "generation or asset mismatch",
            });
        }
        if slot.state != AssetLoadState::Loaded || slot.payload.is_none() {
            self.cache.record_miss();
            return Err(ResourceError::StaleHandle {
                reason: "resource not currently loaded",
            });
        }
        if slot.type_id != Some(TypeId::of::<T>()) {
            return Err(ResourceError::TypeMismatch {
                asset_id: slot.asset_id,
                expected: std::any::type_name::<T>(),
                actual: slot.payload.as_ref().map_or("none", |p| p.type_name),
            });
        }
        let id = slot.asset_id;
        self.cache.record_hit(id);
        let payload = self.slots[handle.slot() as usize].payload.as_ref().unwrap();
        payload
            .data
            .downcast_ref::<T>()
            .ok_or(ResourceError::TypeMismatch {
                asset_id: id,
                expected: std::any::type_name::<T>(),
                actual: payload.type_name,
            })
    }

    /// Returns the latest handle for an already-loaded asset (reflects reloads).
    pub fn latest_handle<T: Send + Sync + 'static>(
        &mut self,
        id: AssetId,
    ) -> ResourceResult<AssetHandle<T>> {
        self.ensure_active()?;
        let slot_idx = *self.by_id.get(&id).ok_or(ResourceError::NotFound(id))?;
        let slot = &self.slots[slot_idx as usize];
        if slot.state != AssetLoadState::Loaded || slot.payload.is_none() {
            self.cache.record_miss();
            return Err(ResourceError::StaleHandle {
                reason: "resource not currently loaded",
            });
        }
        if slot.type_id != Some(TypeId::of::<T>()) {
            return Err(ResourceError::TypeMismatch {
                asset_id: id,
                expected: std::any::type_name::<T>(),
                actual: slot.payload.as_ref().map_or("none", |p| p.type_name),
            });
        }
        self.cache.record_hit(id);
        Ok(AssetHandle::from_parts(
            id,
            slot_idx,
            slot.generation,
            slot.version,
        ))
    }

    /// Increments the active pin count so the cache will never evict this resource.
    pub fn acquire(&mut self, id: AssetId) -> ResourceResult<usize> {
        self.ensure_active()?;
        let count = {
            let slot = self.slot_mut(id)?;
            slot.ref_count = slot.ref_count.saturating_add(1);
            slot.ref_count
        };
        self.cache.set_pinned(id, true);
        Ok(count)
    }

    /// Decrements the active pin count (saturating at 0).
    pub fn release(&mut self, id: AssetId) -> ResourceResult<usize> {
        self.ensure_active()?;
        let count = {
            let slot = self.slot_mut(id)?;
            slot.ref_count = slot.ref_count.saturating_sub(1);
            slot.ref_count
        };
        if count == 0 {
            self.cache.set_pinned(id, false);
        }
        Ok(count)
    }

    /// Unloads an unpinned resource payload while retaining registration metadata.
    pub fn unload(&mut self, id: AssetId) -> ResourceResult<()> {
        self.ensure_active()?;
        let slot = self.slot_mut(id)?;
        if slot.ref_count > 0 {
            return Err(ResourceError::ResourcePinned {
                asset_id: id,
                ref_count: slot.ref_count,
            });
        }
        slot.payload = None;
        slot.type_id = None;
        slot.state = AssetLoadState::Unloaded;
        self.cache.remove(id);
        Ok(())
    }

    /// Removes a resource registration completely (fails if pinned), bumping generation.
    pub fn remove(&mut self, id: AssetId) -> ResourceResult<()> {
        self.ensure_active()?;
        let slot_idx = *self.by_id.get(&id).ok_or(ResourceError::NotFound(id))?;
        if self.slots[slot_idx as usize].ref_count > 0 {
            return Err(ResourceError::ResourcePinned {
                asset_id: id,
                ref_count: self.slots[slot_idx as usize].ref_count,
            });
        }
        self.by_id.remove(&id);
        self.cache.remove(id);
        self.graph.remove_asset(id);
        let slot = &mut self.slots[slot_idx as usize];
        slot.payload = None;
        slot.type_id = None;
        slot.state = AssetLoadState::Unloaded;
        if let Some(next_gen) = slot.generation.checked_add(1) {
            slot.generation = next_gen;
            self.free_list.push_back(slot_idx);
        } else {
            slot.retired = true;
        }
        Ok(())
    }

    /// Returns immutable access to the dependency graph.
    pub fn graph(&self) -> &ResourceDependencyGraph {
        &self.graph
    }

    /// Returns mutable access to the dependency graph.
    pub fn graph_mut(&mut self) -> &mut ResourceDependencyGraph {
        &mut self.graph
    }

    /// Returns the logical path registered for `id`.
    pub fn logical_path(&self, id: AssetId) -> Option<&str> {
        let &idx = self.by_id.get(&id)?;
        Some(self.slots[idx as usize].logical_path.as_str())
    }

    /// Returns the current content SHA-256 hash if loaded.
    pub fn content_hash(&self, id: AssetId) -> Option<&str> {
        let &idx = self.by_id.get(&id)?;
        self.slots[idx as usize]
            .payload
            .as_ref()
            .map(|p| p.content_hash.as_str())
    }

    /// Returns the current [`AssetLoadState`] for `id`.
    pub fn load_state(&self, id: AssetId) -> Option<AssetLoadState> {
        let &idx = self.by_id.get(&id)?;
        Some(self.slots[idx as usize].state)
    }

    /// Returns cache statistics.
    pub fn cache_stats(&self) -> CacheStats {
        self.cache.stats()
    }

    /// Returns the confined asset root, if configured.
    pub fn root(&self) -> Option<&ConfinedAssetRoot> {
        self.root.as_ref()
    }

    /// Shuts down the registry, clearing payloads and rejecting subsequent operations.
    pub fn shutdown(&mut self) {
        for slot in &mut self.slots {
            slot.payload = None;
            slot.type_id = None;
            slot.ref_count = 0;
            slot.state = AssetLoadState::Unloaded;
        }
        self.by_id.clear();
        self.cache.clear();
        self.active = false;
    }

    /// Exports a serializable [`ResourceDiagnosticsSnapshot`].
    pub fn diagnostics_snapshot(&self, pending_count: usize) -> ResourceDiagnosticsSnapshot {
        let mut loaded = 0usize;
        let mut failed = 0usize;
        for &idx in self.by_id.values() {
            match self.slots[idx as usize].state {
                AssetLoadState::Loaded => loaded += 1,
                AssetLoadState::Failed => failed += 1,
                _ => {}
            }
        }
        let cs = self.cache.stats();
        ResourceDiagnosticsSnapshot {
            active: self.active,
            total_resources: self.by_id.len(),
            loaded_resources: loaded,
            pending_resources: pending_count,
            failed_resources: failed,
            cached_bytes: cs.used_bytes,
            pinned_bytes: cs.pinned_bytes,
            budget_bytes: cs.budget_bytes,
            cache_hits: cs.hits,
            cache_misses: cs.misses,
            cache_hit_ratio: cs.hit_ratio(),
            eviction_count: cs.evictions,
            total_loads: self.total_loads,
            failed_loads: self.failed_loads,
            reload_count: self.reload_count,
            dependency_failures: self.graph.failure_count(),
            last_load_us: self.last_load_us,
            last_decode_us: self.last_decode_us,
        }
    }

    fn evict_slot(&mut self, id: AssetId) {
        if let Some(&idx) = self.by_id.get(&id) {
            let slot = &mut self.slots[idx as usize];
            if slot.ref_count == 0 {
                slot.payload = None;
                slot.type_id = None;
                slot.state = AssetLoadState::Evicted;
                self.cache.remove_with_reason(id, true);
            }
        }
    }

    fn slot(&self, id: AssetId) -> ResourceResult<&ResourceSlot> {
        let &idx = self.by_id.get(&id).ok_or(ResourceError::NotFound(id))?;
        Ok(&self.slots[idx as usize])
    }

    fn slot_mut(&mut self, id: AssetId) -> ResourceResult<&mut ResourceSlot> {
        let &idx = self.by_id.get(&id).ok_or(ResourceError::NotFound(id))?;
        Ok(&mut self.slots[idx as usize])
    }
}
