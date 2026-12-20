use crate::mod_manager::modrinth::{fetch_project_versions, ModrinthVersion};
use anyhow::Result;
use reqwest::Client;
use std::collections::HashSet;

/// Recursively resolves required Modrinth dependencies for a target version.
pub async fn resolve_required_dependencies(
    client: &Client,
    root_version: &ModrinthVersion,
    mc_version: &str,
    loader: &str,
) -> Result<Vec<ModrinthVersion>> {
    let mut resolved = Vec::new();
    let mut visited = HashSet::<String>::new();
    visited.insert(root_version.project_id.clone());

    let mut queue: Vec<String> = root_version
        .dependencies
        .iter()
        .filter(|d| d.dependency_type == "required")
        .filter_map(|d| d.project_id.clone())
        .collect();

    while let Some(dep_proj_id) = queue.pop() {
        if !visited.insert(dep_proj_id.clone()) {
            continue;
        }
        let versions =
            fetch_project_versions(client, &dep_proj_id, Some(mc_version), Some(loader)).await?;
        if let Some(best) = versions.into_iter().next() {
            for sub in &best.dependencies {
                if sub.dependency_type == "required" {
                    if let Some(pid) = &sub.project_id {
                        if !visited.contains(pid) {
                            queue.push(pid.clone());
                        }
                    }
                }
            }
            resolved.push(best);
        }
    }
    Ok(resolved)
}
