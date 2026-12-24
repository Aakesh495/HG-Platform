//! Deterministic dependency graph validation and topological load ordering.
//!
//! Uses sorted [`ModId`] ordering and Kahn's algorithm with a `BTreeSet` ready queue so
//! identical mod sets always produce the exact same load order.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::{ModError, ModResult};
use crate::identity::ModId;
use crate::manifest::ModManifest;

/// Output of a successful deterministic dependency resolution pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolutionPlan {
    /// Mod IDs ordered so every dependency loads before its dependents.
    pub load_order: Vec<ModId>,
    /// Optional dependencies that were absent and safely skipped.
    pub skipped_optional: Vec<(ModId, ModId)>,
}

/// Validates duplicates, required/optional dependencies, version constraints, conflicts,
/// and cycles, returning a deterministic topological load order.
pub fn resolve_dependencies(manifests: &[ModManifest]) -> ModResult<ResolutionPlan> {
    let mut by_id: BTreeMap<ModId, &ModManifest> = BTreeMap::new();
    for m in manifests {
        if by_id.contains_key(&m.id) {
            return Err(ModError::DuplicateMod(m.id.clone()));
        }
        by_id.insert(m.id.clone(), m);
    }

    // 1. Validate explicit conflicts symmetrically in deterministic order.
    for (id, m) in &by_id {
        for conflict in &m.conflicts {
            if let Some(other) = by_id.get(&conflict.id) {
                if conflict.version.matches(&other.version) {
                    return Err(ModError::Conflict {
                        mod_id: id.clone(),
                        conflicts_with: conflict.id.clone(),
                        requirement: conflict.version.to_string(),
                    });
                }
            }
        }
    }

    // 2. Build dependency edges (dep -> dependents) and in-degree counts.
    let mut in_degree: BTreeMap<ModId, usize> = by_id.keys().cloned().map(|id| (id, 0)).collect();
    let mut dependents: BTreeMap<ModId, BTreeSet<ModId>> = by_id
        .keys()
        .cloned()
        .map(|id| (id, BTreeSet::new()))
        .collect();
    let mut deps_of: BTreeMap<ModId, BTreeSet<ModId>> = by_id
        .keys()
        .cloned()
        .map(|id| (id, BTreeSet::new()))
        .collect();
    let mut skipped_optional = Vec::new();

    for (id, m) in &by_id {
        for dep in &m.dependencies {
            let Some(target) = by_id.get(&dep.id) else {
                return Err(ModError::MissingDependency {
                    mod_id: id.clone(),
                    dependency: dep.id.clone(),
                    requirement: dep.version.to_string(),
                });
            };
            if !dep.version.matches(&target.version) {
                return Err(ModError::DependencyVersionMismatch {
                    mod_id: id.clone(),
                    dependency: dep.id.clone(),
                    requirement: dep.version.to_string(),
                    found: target.version.to_string(),
                });
            }
            if dependents
                .entry(dep.id.clone())
                .or_default()
                .insert(id.clone())
            {
                *in_degree.entry(id.clone()).or_default() += 1;
                deps_of
                    .entry(id.clone())
                    .or_default()
                    .insert(dep.id.clone());
            }
        }

        for opt in &m.optional_dependencies {
            let Some(target) = by_id.get(&opt.id) else {
                skipped_optional.push((id.clone(), opt.id.clone()));
                continue;
            };
            if !opt.version.matches(&target.version) {
                return Err(ModError::DependencyVersionMismatch {
                    mod_id: id.clone(),
                    dependency: opt.id.clone(),
                    requirement: opt.version.to_string(),
                    found: target.version.to_string(),
                });
            }
            if dependents
                .entry(opt.id.clone())
                .or_default()
                .insert(id.clone())
            {
                *in_degree.entry(id.clone()).or_default() += 1;
                deps_of
                    .entry(id.clone())
                    .or_default()
                    .insert(opt.id.clone());
            }
        }
    }

    // 3. Deterministic Kahn's algorithm using BTreeSet (lexicographical tie-break).
    let mut ready: BTreeSet<ModId> = in_degree
        .iter()
        .filter_map(|(id, &deg)| (deg == 0).then_some(id.clone()))
        .collect();
    let mut load_order = Vec::with_capacity(by_id.len());

    while let Some(node) = ready.pop_first() {
        load_order.push(node.clone());
        if let Some(children) = dependents.get(&node) {
            for child in children {
                if let Some(deg) = in_degree.get_mut(child) {
                    *deg -= 1;
                    if *deg == 0 {
                        ready.insert(child.clone());
                    }
                }
            }
        }
    }

    if load_order.len() != by_id.len() {
        let cycle = find_cycle_path(&deps_of);
        return Err(ModError::CircularDependency { cycle });
    }

    Ok(ResolutionPlan {
        load_order,
        skipped_optional,
    })
}

fn find_cycle_path(deps_of: &BTreeMap<ModId, BTreeSet<ModId>>) -> String {
    let mut visited = BTreeSet::new();
    let mut stack = Vec::new();
    let mut on_stack = BTreeSet::new();

    for start in deps_of.keys() {
        if visited.contains(start) {
            continue;
        }
        if let Some(path) = dfs_cycle(start, deps_of, &mut visited, &mut stack, &mut on_stack) {
            return path;
        }
    }
    "unknown-cycle".to_owned()
}

fn dfs_cycle(
    node: &ModId,
    deps_of: &BTreeMap<ModId, BTreeSet<ModId>>,
    visited: &mut BTreeSet<ModId>,
    stack: &mut Vec<ModId>,
    on_stack: &mut BTreeSet<ModId>,
) -> Option<String> {
    visited.insert(node.clone());
    stack.push(node.clone());
    on_stack.insert(node.clone());

    if let Some(neighbors) = deps_of.get(node) {
        for next in neighbors {
            if !visited.contains(next) {
                if let Some(found) = dfs_cycle(next, deps_of, visited, stack, on_stack) {
                    return Some(found);
                }
            } else if on_stack.contains(next) {
                let start_idx = stack.iter().position(|id| id == next).unwrap_or(0);
                let mut names: Vec<&str> = stack[start_idx..].iter().map(ModId::as_str).collect();
                names.push(next.as_str());
                return Some(names.join(" -> "));
            }
        }
    }

    stack.pop();
    on_stack.remove(node);
    None
}
