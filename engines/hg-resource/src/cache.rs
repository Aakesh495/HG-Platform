//! Size-aware LRU resource cache with active-reference eviction protection.

use std::collections::{HashMap, VecDeque};

use crate::error::{ResourceError, ResourceResult};
use crate::identity::AssetId;

/// Default CPU-side resource cache budget (`128 MiB`, sized for 16 GB APU systems).
pub const DEFAULT_CACHE_BUDGET_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
struct CacheEntry {
    bytes: u64,
    pinned: bool,
    last_access_seq: u64,
}

/// Statistics tracked by [`ResourceCachePolicy`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CacheStats {
    /// Total cache hits.
    pub hits: u64,
    /// Total cache misses.
    pub misses: u64,
    /// Total entries evicted to satisfy memory budget.
    pub evictions: u64,
    /// Total bytes currently accounted in cache.
    pub used_bytes: u64,
    /// Total bytes currently pinned (`ref_count > 0`).
    pub pinned_bytes: u64,
    /// Configured hard CPU byte budget.
    pub budget_bytes: u64,
}

impl CacheStats {
    /// Computes cache hit ratio in `[0.0, 1.0]`, or `0.0` when no lookups occurred.
    pub fn hit_ratio(&self) -> f64 {
        let total = self.hits + self.misses;
        if total == 0 {
            0.0
        } else {
            self.hits as f64 / total as f64
        }
    }
}

/// Size-aware LRU cache tracker protecting actively pinned (`ref_count > 0`) entries.
///
/// Tracks CPU-side byte sizes and returns ordered eviction candidates when a new reservation
/// would exceed `budget_bytes`. Never evicts pinned resources.
#[derive(Debug)]
pub struct ResourceCachePolicy {
    budget_bytes: u64,
    used_bytes: u64,
    pinned_bytes: u64,
    seq: u64,
    entries: HashMap<AssetId, CacheEntry>,
    /// FIFO-updated access queue `(asset_id, seq)` for lazy O(1)-amortized LRU eviction.
    lru_queue: VecDeque<(AssetId, u64)>,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl ResourceCachePolicy {
    /// Creates a new cache policy enforcing `budget_bytes`.
    pub fn new(budget_bytes: u64) -> ResourceResult<Self> {
        if budget_bytes == 0 {
            return Err(ResourceError::InvalidConfig(
                "cache budget_bytes must be > 0".to_owned(),
            ));
        }
        Ok(Self {
            budget_bytes,
            used_bytes: 0,
            pinned_bytes: 0,
            seq: 0,
            entries: HashMap::new(),
            lru_queue: VecDeque::new(),
            hits: 0,
            misses: 0,
            evictions: 0,
        })
    }

    /// Records a cache lookup hit and updates LRU recency.
    pub fn record_hit(&mut self, id: AssetId) -> bool {
        if let Some(entry) = self.entries.get_mut(&id) {
            self.hits += 1;
            self.seq = self.seq.saturating_add(1);
            entry.last_access_seq = self.seq;
            self.lru_queue.push_back((id, self.seq));
            true
        } else {
            self.misses += 1;
            false
        }
    }

    /// Records a cache miss explicitly.
    pub fn record_miss(&mut self) {
        self.misses += 1;
    }

    /// Updates pinned status of a tracked asset.
    pub fn set_pinned(&mut self, id: AssetId, pinned: bool) {
        if let Some(entry) = self.entries.get_mut(&id) {
            if entry.pinned != pinned {
                entry.pinned = pinned;
                if pinned {
                    self.pinned_bytes = self.pinned_bytes.saturating_add(entry.bytes);
                } else {
                    self.pinned_bytes = self.pinned_bytes.saturating_sub(entry.bytes);
                }
            }
        }
    }

    /// Computes unpinned LRU eviction candidates needed to accommodate `needed_bytes`,
    /// returning `Err(ResourceError::BudgetExceeded)` if even evicting all unpinned entries
    /// would still exceed `budget_bytes`.
    pub fn plan_evictions(
        &mut self,
        needed_bytes: u64,
        replacing: Option<AssetId>,
    ) -> ResourceResult<Vec<AssetId>> {
        let replace_bytes = replacing
            .and_then(|id| self.entries.get(&id))
            .map_or(0, |e| e.bytes);
        let projected = self
            .used_bytes
            .saturating_sub(replace_bytes)
            .saturating_add(needed_bytes);
        if projected <= self.budget_bytes {
            return Ok(Vec::new());
        }

        let mut freed = 0u64;
        let to_free = projected - self.budget_bytes;
        let mut victims = Vec::new();
        let mut scanned = Vec::new();

        while freed < to_free {
            let Some((cand, seq)) = self.lru_queue.pop_front() else {
                break;
            };
            let Some(&entry) = self.entries.get(&cand) else {
                continue; // stale queue entry
            };
            if entry.last_access_seq != seq {
                continue; // superseded by newer access
            }
            if entry.pinned || replacing == Some(cand) {
                scanned.push((cand, seq));
                continue;
            }
            victims.push(cand);
            freed = freed.saturating_add(entry.bytes);
        }

        for item in scanned {
            self.lru_queue.push_back(item);
        }

        if freed < to_free {
            // Put popped victims back so planner stays side-effect free on failure.
            for v in victims {
                if let Some(entry) = self.entries.get(&v) {
                    self.lru_queue.push_front((v, entry.last_access_seq));
                }
            }
            return Err(ResourceError::BudgetExceeded {
                requested_bytes: needed_bytes,
                used_bytes: self.used_bytes,
                budget_bytes: self.budget_bytes,
            });
        }
        Ok(victims)
    }

    /// Commits a cache insertion or replacement (after evicting planned victims).
    pub fn insert(&mut self, id: AssetId, bytes: u64, pinned: bool) {
        self.remove(id);
        self.seq = self.seq.saturating_add(1);
        self.used_bytes = self.used_bytes.saturating_add(bytes);
        if pinned {
            self.pinned_bytes = self.pinned_bytes.saturating_add(bytes);
        }
        self.entries.insert(
            id,
            CacheEntry {
                bytes,
                pinned,
                last_access_seq: self.seq,
            },
        );
        self.lru_queue.push_back((id, self.seq));
    }

    /// Removes an entry from cache accounting (counts as eviction if `is_eviction` is true).
    pub fn remove_with_reason(&mut self, id: AssetId, is_eviction: bool) -> Option<u64> {
        let entry = self.entries.remove(&id)?;
        self.used_bytes = self.used_bytes.saturating_sub(entry.bytes);
        if entry.pinned {
            self.pinned_bytes = self.pinned_bytes.saturating_sub(entry.bytes);
        }
        if is_eviction {
            self.evictions += 1;
        }
        Some(entry.bytes)
    }

    /// Removes an entry without incrementing the eviction counter.
    pub fn remove(&mut self, id: AssetId) -> Option<u64> {
        self.remove_with_reason(id, false)
    }

    /// Clears all entries and accounting counters.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.lru_queue.clear();
        self.used_bytes = 0;
        self.pinned_bytes = 0;
    }

    /// Returns a snapshot of cache usage and hit/miss statistics.
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
            used_bytes: self.used_bytes,
            pinned_bytes: self.pinned_bytes,
            budget_bytes: self.budget_bytes,
        }
    }

    /// Estimated heap bytes held by cache metadata tables.
    pub fn estimated_bytes(&self) -> u64 {
        let e = self.entries.capacity() * std::mem::size_of::<(AssetId, CacheEntry)>();
        let q = self.lru_queue.capacity() * std::mem::size_of::<(AssetId, u64)>();
        (e + q) as u64
    }
}
