//! Resource dependency graph with reverse lookup, cycle detection, and reload propagation.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::error::{ResourceError, ResourceResult};
use crate::identity::AssetId;

/// Default hard bound on recursive dependency traversal depth.
pub const DEFAULT_MAX_DEPENDENCY_DEPTH: usize = 32;

/// Directed dependency graph mapping each asset to its dependencies and reverse dependents.
#[derive(Debug, Default)]
pub struct ResourceDependencyGraph {
    deps: HashMap<AssetId, HashSet<AssetId>>,
    rev_deps: HashMap<AssetId, HashSet<AssetId>>,
    max_depth: usize,
    failure_count: u64,
}

impl ResourceDependencyGraph {
    /// Creates an empty dependency graph with default recursion bound.
    pub fn new() -> Self {
        Self::with_max_depth(DEFAULT_MAX_DEPENDENCY_DEPTH)
    }

    /// Creates a dependency graph with an explicit maximum traversal depth (`>= 1`).
    pub fn with_max_depth(max_depth: usize) -> Self {
        Self {
            deps: HashMap::new(),
            rev_deps: HashMap::new(),
            max_depth: max_depth.max(1),
            failure_count: 0,
        }
    }

    /// Replaces the outgoing dependencies of `asset`, rejecting self-cycles and circular paths.
    /// On cycle failure, the graph remains unchanged.
    pub fn set_dependencies(&mut self, asset: AssetId, targets: &[AssetId]) -> ResourceResult<()> {
        for &t in targets {
            if t == asset {
                self.failure_count += 1;
                return Err(ResourceError::CircularDependency(format!(
                    "{asset} -> {asset}"
                )));
            }
        }
        // Snapshot old deps so we can roll back atomically if a cycle is introduced.
        let old = self.deps.remove(&asset).unwrap_or_default();
        for &t in &old {
            if let Some(rev) = self.rev_deps.get_mut(&t) {
                rev.remove(&asset);
            }
        }
        let new_set: HashSet<AssetId> = targets.iter().copied().collect();
        self.deps.insert(asset, new_set.clone());
        for &t in &new_set {
            self.rev_deps.entry(t).or_default().insert(asset);
        }

        if let Some(cycle) = self.find_cycle_from(asset) {
            // Roll back cleanly.
            self.deps.remove(&asset);
            for &t in &new_set {
                if let Some(rev) = self.rev_deps.get_mut(&t) {
                    rev.remove(&asset);
                }
            }
            if !old.is_empty() {
                for &t in &old {
                    self.rev_deps.entry(t).or_default().insert(asset);
                }
                self.deps.insert(asset, old);
            }
            self.failure_count += 1;
            return Err(ResourceError::CircularDependency(cycle));
        }
        Ok(())
    }

    /// Validates that every registered dependency of `asset` satisfies `exists(dep_id)`.
    pub fn validate_exists(
        &mut self,
        asset: AssetId,
        mut exists: impl FnMut(AssetId) -> bool,
    ) -> ResourceResult<()> {
        if let Some(targets) = self.deps.get(&asset) {
            for &t in targets {
                if !exists(t) {
                    self.failure_count += 1;
                    return Err(ResourceError::MissingDependency {
                        asset_id: asset,
                        missing: t,
                    });
                }
            }
        }
        Ok(())
    }

    /// Removes an asset node and detaches its edges from both forward and reverse maps.
    pub fn remove_asset(&mut self, asset: AssetId) {
        if let Some(targets) = self.deps.remove(&asset) {
            for t in targets {
                if let Some(rev) = self.rev_deps.get_mut(&t) {
                    rev.remove(&asset);
                }
            }
        }
        if let Some(dependents) = self.rev_deps.remove(&asset) {
            for d in dependents {
                if let Some(fwd) = self.deps.get_mut(&d) {
                    fwd.remove(&asset);
                }
            }
        }
    }

    /// Returns direct dependencies of `asset`.
    pub fn dependencies_of(&self, asset: AssetId) -> Vec<AssetId> {
        let mut out: Vec<AssetId> = self
            .deps
            .get(&asset)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        out.sort();
        out
    }

    /// Returns direct reverse dependents (assets that depend on `asset`).
    pub fn dependents_of(&self, asset: AssetId) -> Vec<AssetId> {
        let mut out: Vec<AssetId> = self
            .rev_deps
            .get(&asset)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        out.sort();
        out
    }

    /// Computes breadth-first reload propagation order for all transitive dependents of `changed`,
    /// bounded by `max_depth`.
    pub fn reload_propagation_order(&mut self, changed: AssetId) -> ResourceResult<Vec<AssetId>> {
        let mut visited = HashSet::new();
        visited.insert(changed);
        let mut queue = VecDeque::new();
        queue.push_back((changed, 0usize));
        let mut order = Vec::new();

        while let Some((cur, depth)) = queue.pop_front() {
            if depth >= self.max_depth {
                if self.rev_deps.get(&cur).is_some_and(|s| !s.is_empty()) {
                    self.failure_count += 1;
                    return Err(ResourceError::DependencyDepthExceeded(self.max_depth));
                }
                continue;
            }
            let mut nexts = self.dependents_of(cur);
            nexts.sort();
            for dep in nexts {
                if visited.insert(dep) {
                    order.push(dep);
                    queue.push_back((dep, depth + 1));
                }
            }
        }
        Ok(order)
    }

    /// Total dependency validation / cycle / depth failures observed.
    pub const fn failure_count(&self) -> u64 {
        self.failure_count
    }

    fn find_cycle_from(&self, start: AssetId) -> Option<String> {
        let mut visited = HashSet::new();
        let mut stack = Vec::new();
        self.dfs_cycle(start, &mut visited, &mut stack, 0)
    }

    fn dfs_cycle(
        &self,
        node: AssetId,
        visited: &mut HashSet<AssetId>,
        stack: &mut Vec<AssetId>,
        depth: usize,
    ) -> Option<String> {
        if depth > self.max_depth {
            return Some(format!("dependency depth exceeded {}", self.max_depth));
        }
        if let Some(pos) = stack.iter().position(|&id| id == node) {
            let mut parts: Vec<String> = stack[pos..].iter().map(|id| id.to_hex()).collect();
            parts.push(node.to_hex());
            return Some(parts.join(" -> "));
        }
        if !visited.insert(node) {
            return None;
        }
        stack.push(node);
        if let Some(targets) = self.deps.get(&node) {
            for &next in targets {
                if let Some(cycle) = self.dfs_cycle(next, visited, stack, depth + 1) {
                    return Some(cycle);
                }
            }
        }
        stack.pop();
        None
    }
}
