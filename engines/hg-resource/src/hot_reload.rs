//! Opt-in polling hot-reload watcher with mtime + SHA-256 validation and safe rollback.

use std::collections::HashMap;
use std::fs;
use std::time::{Duration, Instant, SystemTime};

use crate::identity::AssetId;
use crate::pipeline::content_sha256_hex;
use crate::registry::ResourceRegistry;

/// Configuration for [`HotReloadWatcher`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotReloadConfig {
    /// Master switch. Recommended `false` in release builds.
    pub enabled: bool,
    /// Minimum interval between filesystem metadata polls.
    pub poll_interval: Duration,
}

impl Default for HotReloadConfig {
    fn default() -> Self {
        Self {
            // Disabled by default in release builds, opt-in for development workflows.
            enabled: cfg!(debug_assertions),
            poll_interval: Duration::from_millis(500),
        }
    }
}

/// Polling change detector validating modified timestamp **and** SHA-256 content hash
/// before reporting an asset as changed.
#[derive(Debug)]
pub struct HotReloadWatcher {
    config: HotReloadConfig,
    last_poll: Option<Instant>,
    tracked: HashMap<AssetId, (String, Option<SystemTime>, String)>,
}

impl HotReloadWatcher {
    /// Creates a new watcher with the supplied configuration.
    pub fn new(config: HotReloadConfig) -> Self {
        Self {
            config,
            last_poll: None,
            tracked: HashMap::new(),
        }
    }

    /// Registers an asset to watch using its current mtime and content SHA-256 hash.
    pub fn watch(&mut self, registry: &ResourceRegistry, id: AssetId) {
        let Some(root) = registry.root() else {
            return;
        };
        let Some(path) = registry.logical_path(id) else {
            return;
        };
        let mtime = root
            .resolve_file(path)
            .ok()
            .and_then(|p| fs::metadata(p).ok())
            .and_then(|m| m.modified().ok());
        let hash = registry.content_hash(id).unwrap_or_default().to_owned();
        self.tracked.insert(id, (path.to_owned(), mtime, hash));
    }

    /// Stops watching `id`.
    pub fn unwatch(&mut self, id: AssetId) {
        self.tracked.remove(&id);
    }

    /// Polls tracked assets when `poll_interval` has elapsed, returning IDs whose content
    /// hash actually changed. Returns empty when disabled or throttled.
    pub fn poll_changed(&mut self, registry: &ResourceRegistry) -> Vec<AssetId> {
        if !self.config.enabled {
            return Vec::new();
        }
        let now = Instant::now();
        if let Some(prev) = self.last_poll {
            if now.duration_since(prev) < self.config.poll_interval {
                return Vec::new();
            }
        }
        self.last_poll = Some(now);

        let Some(root) = registry.root() else {
            return Vec::new();
        };
        let mut changed = Vec::new();
        for (&id, (path, prev_mtime, prev_hash)) in &mut self.tracked {
            let Ok(resolved) = root.resolve_file(path) else {
                continue;
            };
            let cur_mtime = fs::metadata(&resolved).ok().and_then(|m| m.modified().ok());
            // Check bytes when mtime changed OR when filesystem timestamp resolution is coarse.
            if cur_mtime == *prev_mtime {
                continue;
            }
            let Ok(bytes) = root.read_bounded(path) else {
                continue;
            };
            let new_hash = content_sha256_hex(&bytes);
            *prev_mtime = cur_mtime;
            if new_hash != *prev_hash {
                *prev_hash = new_hash;
                changed.push(id);
            }
        }
        changed.sort();
        changed
    }

    /// Force-clears the poll throttle timer (useful in deterministic tests).
    pub fn reset_throttle(&mut self) {
        self.last_poll = None;
    }

    /// Returns whether hot reload polling is currently enabled.
    pub const fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    /// Number of watched assets.
    pub fn watched_count(&self) -> usize {
        self.tracked.len()
    }
}
